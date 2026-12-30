//! Replies to the read-only agent CLI (#585) of the `cli` extension. Every
//! reply is read from the store through the other handles, which keep their
//! own extension checks; nothing here marks a notice read, starts network or
//! model work, or shows a window. The request and reply contract is
//! [`crate::cli`].

use super::App;
use crate::time::KST;
use crate::{
    archive::model::{ArchiveQuery, DocumentItem},
    cli::{self, Command, Error, ErrorCode, Reply},
    extensions::{
        self, off_message, CALENDAR, CLI, CYBERCAMPUS, EMAIL, MEALS, NOTICES, RECOMMENDATIONS, WEEK,
    },
    storage::{
        calendar::CalendarTodo,
        cybercampus::CybercampusTask,
        mail::{MailAccount, MailMessageItem},
        notice_dates::{CalendarEvent, CalendarNoticeDates, NoticeDate},
        personalization::PersonalizedRecommendation,
        with_store, Store, NOTICE_MISSING,
    },
};
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use rhythm_sources::catalog::CYBERCAMPUS_FAMILY;
use serde::Serialize;
use serde_json::{json, Value};

/// 오늘 lists at most this many recommendations, as the 오늘 page does.
const TODAY_RECOMMENDATIONS: u32 = 8;
/// 오늘 lists at most this many unread notices; `total` counts them all.
const TODAY_UNREAD: u32 = 20;
/// 오늘's todos, dates and tasks cover today and the next six days.
const TODAY_DAYS: i64 = 6;

pub struct Cli<'a>(pub(super) &'a App);

impl Cli<'_> {
    /// Answers one request read from a caller. Every reply, an error too, is
    /// one line of JSON; [`Reply::exit_code`] says how the command ends.
    pub async fn respond(&self, request: &[u8]) -> Reply {
        self.respond_at(request, ZonedDateTime::now()).await
    }

    async fn respond_at(&self, request: &[u8], now: ZonedDateTime) -> Reply {
        match self.answer(request, &now).await {
            Ok((freshness, data)) => Reply::data(
                &now.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                freshness,
                data,
            ),
            Err(error) => Reply::error(error),
        }
    }

    async fn answer(&self, request: &[u8], now: &ZonedDateTime) -> Result<(Value, Value), Error> {
        let on = self.read(extensions::list).await?;
        let on: Vec<&str> = on.iter().filter(|e| e.enabled).map(|e| e.id).collect();
        let on = |id: &str| on.contains(&id);
        if !on(CLI) {
            return Err(Error::off(off_message(CLI)));
        }
        let command = Command::parse(request)?;
        let data = match command {
            Command::Today => self.today(&on, now).await?,
            Command::Tasks => {
                require(on(CYBERCAMPUS), CYBERCAMPUS)?;
                let now = now.timestamp();
                let tasks = self
                    .0
                    .cybercampus()
                    .tasks()
                    .await
                    .map_err(Error::unavailable)?;
                json!({ "items": tasks.iter().map(|t| task(t, now)).collect::<Vec<_>>() })
            }
            Command::Calendar { from, to } => self.calendar(&on, &from, &to, now).await?,
            Command::Notices { since, limit } => {
                require(on(NOTICES) || on(CYBERCAMPUS), NOTICES)?;
                self.notices(since.as_deref(), limit.unwrap_or(cli::DEFAULT_NOTICES))
                    .await?
            }
            Command::Notice { id } => self.notice(id).await?,
            Command::Interests => {
                require(on(RECOMMENDATIONS), RECOMMENDATIONS)?;
                let snapshot = self
                    .0
                    .personalization()
                    .snapshot()
                    .await
                    .map_err(Error::unavailable)?;
                json!({
                    "profile": {
                        // The university field left the profile (#742); schema 1
                        // keeps its key as an empty string.
                        "university": "",
                        "department": snapshot.profile.department,
                        "study_level": snapshot.profile.study_level,
                    },
                    "learning": snapshot.learning_enabled,
                    "items": snapshot.interests.iter().map(|interest| json!({
                        "name": interest.name,
                        "aliases": interest.aliases,
                        "priority": interest.priority,
                        "polarity": interest.polarity,
                        "origin": interest.origin,
                        "evidence_count": interest.evidence_count,
                    })).collect::<Vec<_>>(),
                })
            }
            Command::Meals => {
                require(on(MEALS), MEALS)?;
                let meals = self.read(|s| s.meal_weeks(&korean_day(now))).await?;
                json!({ "today": meals.today, "weeks": meals.weeks })
            }
            Command::Mails { limit } => {
                require(on(EMAIL), EMAIL)?;
                self.mails(limit.unwrap_or(cli::DEFAULT_MAILS)).await?
            }
            Command::Mail { id } => {
                require(on(EMAIL), EMAIL)?;
                self.mail(id).await?
            }
        };
        Ok((self.freshness(now).await?, data))
    }

    /// Reads the store under a shared operation lease, as the handles do.
    /// The lease ends before any handle call, which takes its own.
    async fn read<T>(&self, read: impl FnOnce(&Store) -> Result<T, String>) -> Result<T, Error> {
        let _lease = self
            .0
            .operation_gate
            .shared()
            .await
            .map_err(Error::unavailable)?;
        with_store(&self.0.store, read).map_err(Error::unavailable)
    }

    /// When the data last came in: the feed's last successful sync and
    /// Cybercampus's last successful run.
    async fn freshness(&self, now: &ZonedDateTime) -> Result<Value, Error> {
        let (feed, sources) = self
            .read(|s| Ok((s.feed_status(now.timestamp())?.checked_at, s.sources()?)))
            .await?;
        let cybercampus = sources
            .iter()
            .filter(|source| source.definition.family == CYBERCAMPUS_FAMILY)
            .filter_map(|source| source.last_success.clone())
            .max();
        Ok(json!({ "feed_synced_at": feed, "cybercampus_synced_at": cybercampus }))
    }

    async fn today(&self, on: &impl Fn(&str) -> bool, now: &ZonedDateTime) -> Result<Value, Error> {
        let today = now.date();
        let last = (today + TODAY_DAYS.days()).to_string();
        let from = today.to_string();
        let recommendations = if on(RECOMMENDATIONS) {
            let picks = self
                .0
                .personalization()
                .recommendations(TODAY_RECOMMENDATIONS)
                .await
                .map_err(Error::unavailable)?;
            json!({
                "items": picks.items.iter().map(recommendation).collect::<Vec<_>>(),
                "has_preferences": picks.has_preferences,
            })
        } else {
            disabled(RECOMMENDATIONS)
        };
        let unread = if on(NOTICES) || on(CYBERCAMPUS) {
            let page = self
                .0
                .archive()
                .query(ArchiveQuery {
                    subscribed_only: true,
                    unread_only: true,
                    limit: Some(TODAY_UNREAD),
                    ..ArchiveQuery::default()
                })
                .await
                .map_err(Error::unavailable)?;
            json!({
                "items": page.items.iter().map(notice).collect::<Vec<_>>(),
                "total": page.total,
            })
        } else {
            disabled(NOTICES)
        };
        let tasks = if on(CYBERCAMPUS) {
            let utc = now.timestamp();
            let tasks = self
                .0
                .cybercampus()
                .tasks()
                .await
                .map_err(Error::unavailable)?;
            let due_soon = tasks.iter().filter(|t| {
                t.open(utc) && (t.pending || due_day(t).is_some_and(|day| day <= last.as_str()))
            });
            json!({ "items": due_soon.map(|t| task(t, utc)).collect::<Vec<_>>() })
        } else {
            disabled(CYBERCAMPUS)
        };
        let todos = if on(CALENDAR) {
            let todos = self
                .0
                .calendar()
                .todos(&from, &last)
                .await
                .map_err(Error::unavailable)?;
            json!({ "items": todos.iter().filter(|t| !t.done).map(todo).collect::<Vec<_>>() })
        } else {
            disabled(CALENDAR)
        };
        let dates = if on(CALENDAR) || on(WEEK) {
            let dates = self
                .0
                .calendar()
                .notice_dates(&from, &last)
                .await
                .map_err(Error::unavailable)?;
            notice_dates(&dates)
        } else {
            disabled(CALENDAR)
        };
        let meals = if on(MEALS) {
            let day = korean_day(now);
            let meals = self.read(|s| s.meal_weeks(&day)).await?;
            let week = meals
                .weeks
                .iter()
                .find(|week| week.days.iter().any(|d| d.day == day));
            json!({
                "day": day,
                "menu": week.and_then(|w| w.days.iter().find(|d| d.day == day)),
                "low_resolution": week.map(|w| w.low_resolution),
                "image_url": week.map(|w| &w.image_url),
            })
        } else {
            disabled(MEALS)
        };
        Ok(json!({
            "date": from,
            "recommendations": recommendations,
            "unread_notices": unread,
            "tasks": tasks,
            "todos": todos,
            "notice_dates": dates,
            "meals": meals,
        }))
    }

    async fn calendar(
        &self,
        on: &impl Fn(&str) -> bool,
        from: &str,
        to: &str,
        now: &ZonedDateTime,
    ) -> Result<Value, Error> {
        if !on(CALENDAR) && !on(WEEK) {
            return Err(Error::off(
                "캘린더와 앞으로 7일 확장 기능이 모두 꺼져 있습니다.",
            ));
        }
        let todos = if on(CALENDAR) {
            let todos = self
                .0
                .calendar()
                .todos(from, to)
                .await
                .map_err(Error::unavailable)?;
            json!({ "items": todos.iter().map(todo).collect::<Vec<_>>() })
        } else {
            disabled(CALENDAR)
        };
        let tasks = if on(CYBERCAMPUS) {
            let utc = now.timestamp();
            let tasks = self
                .0
                .cybercampus()
                .tasks()
                .await
                .map_err(Error::unavailable)?;
            let in_range = tasks
                .iter()
                .filter(|t| due_day(t).is_some_and(|day| from <= day && day <= to));
            json!({ "items": in_range.map(|t| task(t, utc)).collect::<Vec<_>>() })
        } else {
            disabled(CYBERCAMPUS)
        };
        let dates = self
            .0
            .calendar()
            .notice_dates(from, to)
            .await
            .map_err(Error::unavailable)?;
        Ok(json!({
            "from": from,
            "to": to,
            "todos": todos,
            "tasks": tasks,
            "notice_dates": notice_dates(&dates),
        }))
    }

    async fn notices(&self, since: Option<&str>, limit: u32) -> Result<Value, Error> {
        let page = self
            .0
            .archive()
            .query(ArchiveQuery {
                subscribed_only: true,
                limit: Some(limit),
                ..ArchiveQuery::default()
            })
            .await
            .map_err(Error::unavailable)?;
        let fetched = page.items.len();
        // Newest first, so the notices from `since` on are a prefix.
        let items: Vec<_> = page
            .items
            .iter()
            .take_while(|item| since.is_none_or(|since| published_day(item) >= since))
            .collect();
        // More match when the whole page matched and the archive holds more.
        let more = items.len() == fetched && page.total > fetched as u64;
        Ok(json!({
            "items": items.into_iter().map(notice).collect::<Vec<_>>(),
            "more": more,
        }))
    }

    async fn notice(&self, id: i64) -> Result<Value, Error> {
        // The reader is core: a notice stays readable with its source off.
        let detail = self.0.archive().document(id, None).await.map_err(|error| {
            if error == NOTICE_MISSING {
                Error::new(ErrorCode::NotFound, error)
            } else {
                Error::unavailable(error)
            }
        })?;
        let dates = self
            .0
            .archive()
            .document_dates(id)
            .await
            .map_err(Error::unavailable)?;
        let (body, truncated) = bounded(&detail.body_text, cli::MAX_BODY);
        Ok(json!({
            "notice": notice(&detail.item),
            "url": detail.canonical_url,
            "trashed": detail.item.trashed,
            "removed": detail.removed,
            "summary_only": detail.summary_only,
            "body": body,
            "body_truncated": truncated,
            "dates": dates.iter().map(date).collect::<Vec<_>>(),
            "attachments": detail.resources.iter().map(|resource| json!({
                "filename": resource.filename,
                "kind": resource.kind,
                "status": resource.status,
                "mime": resource.mime,
                "bytes": resource.bytes,
            })).collect::<Vec<_>>(),
        }))
    }
}

impl Cli<'_> {
    /// The newest stored mail, read locally: listing it never syncs or
    /// changes a flag.
    async fn mails(&self, limit: u32) -> Result<Value, Error> {
        let mail = self.0.mail();
        let accounts = mail.accounts().await.map_err(Error::unavailable)?;
        let (items, total) = mail.recent(limit).await.map_err(Error::unavailable)?;
        let more = total > items.len() as u64;
        Ok(json!({
            "accounts": accounts.iter().map(mail_account).collect::<Vec<_>>(),
            "items": items.iter().map(|recent| {
                mail_item(&recent.item, &recent.address, &recent.folder, recent.role)
            }).collect::<Vec<_>>(),
            "more": more,
        }))
    }

    /// One stored message's plain text, never its HTML.
    async fn mail(&self, id: i64) -> Result<Value, Error> {
        let mail = self.0.mail();
        let message = mail.message(id).await.map_err(|error| {
            if error == super::mail::MESSAGE_MISSING {
                Error::new(ErrorCode::NotFound, error)
            } else {
                Error::unavailable(error)
            }
        })?;
        let accounts = mail.accounts().await.map_err(Error::unavailable)?;
        let account = accounts.iter().find(|a| a.id == message.item.account_id);
        let folder =
            account.and_then(|a| a.folders.iter().find(|f| f.id == message.item.folder_id));
        let (body, truncated) = bounded(&message.body_text, cli::MAX_MAIL_BODY);
        Ok(json!({
            "message": mail_item(
                &message.item,
                account.map_or("", |a| a.address.as_str()),
                folder.map_or("", |f| f.display_name.as_str()),
                folder.and_then(|f| f.role),
            ),
            "to": message.to,
            "cc": message.cc,
            "body": body,
            "body_truncated": truncated,
            "attachments": message.attachments.iter().map(|attachment| json!({
                "name": attachment.name,
                "mime": attachment.mime,
                "size": attachment.size,
            })).collect::<Vec<_>>(),
        }))
    }
}

fn mail_account(account: &MailAccount) -> Value {
    json!({
        "address": account.address,
        "service": account.preset,
        "synced_at": account.synced_at,
        "last_error": account.last_error,
    })
}

fn mail_item(
    item: &MailMessageItem,
    address: &str,
    folder: &str,
    role: Option<crate::mail::session::Role>,
) -> Value {
    json!({
        "id": item.id,
        "account": address,
        "folder": { "name": folder, "role": role },
        "subject": item.subject,
        "from": item.from,
        "sent_at": item.sent_at,
        "received_at": item.received_at,
        "seen": item.seen,
        "too_large": item.too_large,
        "has_attachments": item.has_attachments,
    })
}

fn require(on: bool, id: &str) -> Result<(), Error> {
    if on {
        Ok(())
    } else {
        Err(Error::off(off_message(id)))
    }
}

/// A part of 오늘 whose extension is off.
fn disabled(id: &str) -> Value {
    json!({ "disabled": true, "message": off_message(id) })
}

/// Today in Korea, which menu weeks are dated by.
fn korean_day(now: &ZonedDateTime) -> String {
    KST.to_datetime(now.timestamp()).date().to_string()
}

fn due_day(task: &CybercampusTask) -> Option<&str> {
    task.due_at.as_deref()?.get(..10)
}

fn published_day(item: &DocumentItem) -> &str {
    item.published_at.get(..10).unwrap_or(&item.published_at)
}

/// At most `limit` bytes of `text`, cut at a character boundary.
fn bounded(text: &str, limit: usize) -> (&str, bool) {
    if text.len() <= limit {
        return (text, false);
    }
    let end = (0..=limit)
        .rev()
        .find(|&end| text.is_char_boundary(end))
        .unwrap_or(0);
    (&text[..end], true)
}

#[derive(Serialize)]
struct Notice<'a> {
    id: i64,
    title: &'a str,
    source: &'a str,
    category: Option<&'a str>,
    published_at: &'a str,
    unread: bool,
    saved: bool,
    snippet: &'a str,
}

fn notice(item: &DocumentItem) -> Notice<'_> {
    Notice {
        id: item.id,
        title: &item.title,
        source: &item.source_name,
        category: item.category.as_deref(),
        published_at: &item.published_at,
        unread: !item.is_read,
        saved: item.saved,
        snippet: &item.snippet,
    }
}

fn recommendation(pick: &PersonalizedRecommendation) -> Value {
    let mut value = json!(notice(&pick.item));
    value["reasons"] = json!(pick.reasons);
    value
}

fn task(task: &CybercampusTask, now: Timestamp) -> Value {
    json!({
        "course": task.course_name,
        "title": task.title,
        "category": task.category,
        "label": task.label,
        "week": task.week,
        "opens_at": task.opens_at,
        "due_at": task.due_at,
        "late_due_at": task.late_due_at,
        "status": task.status,
        "submitted_at": task.submitted_at,
        "open": task.open(now),
    })
}

fn todo(todo: &CalendarTodo) -> Value {
    json!({
        "id": todo.id,
        "title": todo.title,
        "day": todo.day,
        "time": todo.time,
        "memo": todo.memo,
        "done": todo.done,
        "notice_id": todo.document_id,
    })
}

fn date(date: &NoticeDate) -> Value {
    json!({
        "notice_id": date.document_id,
        "notice_title": date.title,
        "kind": date.kind,
        "label": date.label,
        "day": date.day,
        "time": date.time,
        "end_day": date.end_day,
        "end_time": date.end_time,
    })
}

fn event(event: &CalendarEvent) -> Value {
    json!({ "title": event.title, "start_day": event.start_day, "end_day": event.end_day })
}

fn notice_dates(dates: &CalendarNoticeDates) -> Value {
    json!({
        "items": dates.dates.iter().map(date).collect::<Vec<_>>(),
        "all_deadlines": dates.all_deadlines,
        "academic_events": dates.academic.then(|| dates.events.iter().map(event).collect::<Vec<_>>()),
    })
}

#[cfg(test)]
mod tests;
