---
name: Rhythm
description: Korean-first, local-first desktop command center for Sogang notices (macOS Apple Silicon, Linux and Windows 11), drawn in native Mac system grammar.
colors:
  bg: "#ffffff"
  sidebar: "#f0f0f2"
  surface: "#ffffff"
  pane: "#fafafb"
  field: "#ffffff"
  text: "#1d1d1f"
  text-2: "#3a3a3e"
  secondary: "#5c5c61"
  muted: "#68686d"
  line: "#e4e4e7"
  line-strong: "#cfcfd4"
  hover: "rgb(0 0 0 / .045)"
  accent: "#0a62d0"
  accent-fill: "#0a62d0"
  accent-text: "#ffffff"
  soft: "#e3edfb"
  danger: "#c0281c"
  family-main: "#d0344a"
  family-computing: "#d9730d"
  family-engineering: "#1c9a5f"
  family-other: "#8e8e93"
  bg-dark: "#1e1e20"
  sidebar-dark: "#29292c"
  surface-dark: "#232326"
  pane-dark: "#212124"
  field-dark: "#2a2a2d"
  text-dark: "#f2f2f5"
  text-2-dark: "#d6d6db"
  secondary-dark: "#afafb5"
  muted-dark: "#9c9ca3"
  line-dark: "#36363a"
  line-strong-dark: "#4a4a4f"
  hover-dark: "rgb(255 255 255 / .06)"
  accent-dark: "#6aa6ff"
  accent-fill-dark: "#2368d4"
  accent-text-dark: "#ffffff"
  soft-dark: "#233753"
  danger-dark: "#ff7c70"
  family-main-dark: "#ff6b7d"
  family-computing-dark: "#ffa24d"
  family-engineering-dark: "#3fcf8a"
  family-other-dark: "#98989f"
typography:
  display:
    fontFamily: "Interlude Display, Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "26px"
    fontWeight: 700
    lineHeight: 1.25
    letterSpacing: "-0.02em"
  headline:
    fontFamily: "Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "15px"
    fontWeight: 650
  title:
    fontFamily: "Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "14px"
    fontWeight: 500
    lineHeight: 1.45
  body:
    fontFamily: "Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.5
  meta:
    fontFamily: "Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    fontFeature: "tnum"
  label:
    fontFamily: "Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "11px"
    fontWeight: 600
  pane-title:
    fontFamily: "Interlude Display, Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "20px"
    fontWeight: 700
    lineHeight: 1.3
    letterSpacing: "-0.015em"
  empty-title:
    fontFamily: "Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "17px"
    fontWeight: 600
    lineHeight: 1.5
  footnote:
    fontFamily: "Interlude Variable, Interlude, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "11px"
    fontWeight: 400
    lineHeight: 1.7
rounded:
  bar: "2px"
  row: "6px"
  panel: "8px"
  card: "10px"
  pill: "13px"
  circle: "50%"
spacing:
  sidebar: "232px"
  sidebar-compact: "200px"
  sidebar-icon: "60px"
  week-pane: "clamp(360px, 34vw, 520px)"
  content-x: "32px"
  block-gap: "28px"
  settings-nav: "176px"
  settings-pane: "680px"
  content-max: "880px"
components:
  button-primary:
    backgroundColor: "{colors.accent-fill}"
    textColor: "{colors.accent-text}"
    rounded: "{rounded.row}"
    padding: "5px 14px"
    height: "28px"
  button-secondary:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.text}"
    rounded: "{rounded.row}"
    padding: "5px 14px"
    height: "28px"
  source-item:
    textColor: "{colors.text}"
    typography: "{typography.body}"
    rounded: "{rounded.row}"
    padding: "5px 10px"
    height: "30px"
  source-item-active:
    backgroundColor: "{colors.soft}"
    textColor: "{colors.text}"
    rounded: "{rounded.row}"
  chip:
    textColor: "{colors.secondary}"
    typography: "{typography.meta}"
    rounded: "{rounded.row}"
    padding: "0 9px"
    height: "26px"
  chip-pressed:
    backgroundColor: "{colors.soft}"
    textColor: "{colors.accent}"
    rounded: "{rounded.row}"
  day-number-today:
    backgroundColor: "{colors.accent-fill}"
    textColor: "{colors.accent-text}"
    rounded: "{rounded.circle}"
    size: "26px"
  banner:
    backgroundColor: "{colors.pane}"
    textColor: "{colors.text}"
    rounded: "{rounded.panel}"
    padding: "11px 14px"
  week-pane:
    backgroundColor: "{colors.pane}"
    width: "clamp(360px, 34vw, 520px)"
    padding: "30px 20px 24px"
  settings-group:
    backgroundColor: "{colors.pane}"
    rounded: "{rounded.card}"
  settings-row:
    textColor: "{colors.text}"
    typography: "{typography.body}"
    padding: "8px 14px"
    height: "46px"
  pane-item-active:
    backgroundColor: "{colors.soft}"
    textColor: "{colors.text}"
    rounded: "{rounded.row}"
    height: "30px"
  board-tile:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.text-2}"
    rounded: "{rounded.card}"
    padding: "11px 12px"
    height: "72px"
  board-tile-on:
    backgroundColor: "{colors.accent-fill}"
    textColor: "{colors.accent-text}"
    rounded: "{rounded.card}"
  model-tile:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.text}"
    rounded: "{rounded.card}"
    padding: "12px 12px 10px 14px"
  model-tile-selected:
    backgroundColor: "{colors.soft}"
    textColor: "{colors.text}"
    rounded: "{rounded.card}"
  interest-chip:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.text}"
    rounded: "{rounded.pill}"
    padding: "2px 11px"
    height: "26px"
  popover:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.text-2}"
    rounded: "{rounded.card}"
    padding: "12px 14px"
    width: "300px"
---

# Design — Quiet Intelligence

Rhythm is an information-first personal command center, not a chatbot dashboard. The archive is the core; local AI classification is an optional, labeled layer beside it, and recommendations come from deterministic local signals that work without a model or network. Background features are opt-in, except the announce-only automatic update check in builds with the updater key; builds without it show manual update steps. A new profile opens the first-run setup flow (see [First-run setup](#first-run-setup)); an empty archive also shows one card on Today, 아직 받은 공지가 없습니다 with 초기 설정 이어서 하기, which resumes it at the 기능 step instead of explaining the steps. Destructive actions (restore, personalization reset, deleting an interest or learned memory, clearing notification history, deleting a managed model) require a confirmation that names what changes and what is kept. A confirmation leads with its question as the heading (`이 공지를 영구 삭제할까요?`), with what is lost and what is kept in the text under it; an action that removes something for good gets the danger confirm button, while restore and update installs keep the primary one. Keyboard focus starts on 취소, and Return never confirms on its own. Empty states distinguish a cold start from tailored results; fictional summaries and fabricated activity never fill them. The same UI runs on macOS and Windows; platform wording follows the platform the app was built for. Windows keep the system title bar; where a Linux compositor leaves decorations to the app (GNOME on Wayland, #647), each window draws gpui-component's title bar instead: the window title centered, the desktop's own button layout, and a close button that makes the same decision as the system one (`decorations.rs`). GPUI sizes such a window by its whole surface, shadow margin and title bar included, so a window opens that much larger and its content keeps the size it has under a system frame; the mini window saves only the content size. The minimum size is the content's too: GPUI hands the compositor the minimum for the window inside its shadow margin, so the frame's border and title bar are added to it. Each window resizes from its frame edges and corners (gpui-component's frame). GPUI tells which frame a window gets only once it exists, so the first window of a launch opens at the plain size and minimum and shows that much less content.

The visual system is a native macOS app drawn without irony, with Things 3 and Fantastical as the craft bar (standing user decision recorded in `PRODUCT.md`). The YAML frontmatter above is the normative token list; `.impeccable/design.json` carries the matching component snippets, motion and breakpoints. The shell (sidebar, page header, banners), Today and Settings were redesigned in this system. The reader and the reader's AI panel already use the same tokens but keep their earlier geometry and have not been redesigned yet.

## Korean-first navigation

Navigation is a macOS source list. The four primary views **오늘 · 받은 소식 · 검색 · 보관함** sit at the top, extension groups follow, and **설정** sits at the bottom. Labels, feedback and application-facing errors use natural Korean; product identifiers and model names stay recognizable.

| View | Current behavior |
| --- | --- |
| 오늘 | Recent ranked notices as one-line rows; cold-start recent items are explicitly not personalized. A rolling seven-day pane from today shows today's notices and dates found in saved notices. |
| 받은 소식 | Full paginated chronological archive with unread/source/date/original-category filters and save controls. Recommendations never silently replace the inbox. |
| 검색 | Explicit local title/body search, mixed Korean/English/numeric terms, plain-text snippets (with a query only; line breaks and whitespace runs collapsed to single spaces, clamped to two lines with an ellipsis) and highlighted matches. Defaults to 관련도순 once a query is submitted; without one the list is newest first and the sort select says 게시일 최신순; with the local classifier, notices similar in meaning join the results with a quiet `검색어는 없지만 뜻이 비슷한 공지` note. |
| 보관함 | User-saved notices, independent of extension enablement. Saving contributes only bounded local evidence and does not make attachments available automatically. |
| 기회 | Added by AI 분류. Notices classified as 공모전·대회, 인턴·채용, 교육·프로그램 or 행사·활동, nearest open deadline first, then those without one. Each row's meta line ends with the shared deadline label (`clock::deadline`: `마감 12월 1일 (화) 오후 6:00 · D-9`, `오늘 마감 오후 6:00`, `마감 지남 · 11월 20일 (금)`): semibold secondary text, danger colour within 24 hours, muted when closed; the words carry the meaning, not the colour. No sort select; AI 분류 chips narrow to one category and **마감 지난 공지도 보기** adds closed notices. |
| 식단 | Added by 식단 (#318). A toolbar heading names the cafeteria and the week (`벨라르미노 학사 · 11/23 – 11/29`) and, once next week is published, carries an 이번 주/다음 주 `.segmented` switch; a `tablist` of seven day tabs (weekday over `M/D`, arrow/Home/End keys) that opens on today (next week on its Monday). Today's tab shows `오늘` in place of its date, in bold with a screen-reader "(오늘)". The panel is a list of rows where the breakfast options sit under one `조식` label (`한식`, `간편식`, `공통 (매일)`), then `컵밥` (with its time in the clock format), `석식` and `음료 (매일)`; a closed meal reads "운영하지 않음" and a blank cell "메뉴표에 없음". When every daily meal of the chosen day is closed, one line reads "이 날은 식당을 운영하지 않습니다." and only the weekly rows with items stay. On today's tab only, the next meal is marked with a small accent `다음` and a heavier weight: the next served meal still ahead in KST (조식 before 10:00, 컵밥 before its printed time or 14:00, 석식 after); a closed or blank meal is not marked and no serving time is shown. A footnote says the text was read from the menu image (plus, for a small image, that names may differ) above a "메뉴표 원본 보기" button. An unreadable week shows only an empty state with that button. A missing week with 서강대학교 공지 on says "이번 주 식단이 아직 없습니다" with "학사 식당 메뉴표가 올라오면 자동으로 받아 옵니다."; with it off the empty state says "서강대학교 공지를 켜야 식단을 받을 수 있습니다" with **확장 기능 설정 열기 →** and without the note. While 서강대학교 공지 is off and a week shows, a note says no new menus arrive, with a link to 확장 기능; that menus come with 서강대학교 공지 is the page's ⓘ. |
| 열람실 | Added by 열람실 (#349). Answer first (#742 C7): a toolbar with **지금 확인** (확인 취소 while a check runs), the 자동 확인 switch with one status line (`N분마다 · 다음 확인 오후 3:05`, `자동 확인 중`, `자동 확인이 꺼져 있습니다.` or `자동 확인이 중단되었습니다.`) and a small 미니 창 열기 button. Below it, one selectable row per checked room (a list item with `aria-selected`, the selected background gliding): the room name, a large tabular `N석 / 전체 N석` or the room's state (확인 실패, 확인 중, 아직 확인하지 않음 …), and one relative freshness line (danger and `오래된 정보 ·` once stale; the source time in the tooltip and name, the check time in the description). Pressing a row makes that room the shown one, starting no school request. The shown room's card has the heading, the count with `/ 전체 N석` and the freshness line on one row, the empty numbers with ★ favorites, the local 번호 검색 field (검색 해제 only while there is a query; one validation sentence `1부터 N 사이의 정수를 입력해 주세요.`), and the collapsible 배치도. The page has no checklist, interval, favorite or alert forms and no separate 표시할 열람실 select; those settings live in 설정 → 열람실. The 배치도 opens at a fit zoom (50–100%) with the first free seat scrolled into view, draws occupied seats' × smaller and lighter so their numbers stay legible, and its reset returns to that fit. |
| 메일 | Added by 메일 (#586). The user's own mail, read-only: opening a message marks it read on this device only (never on the server) and its row shows 읽음 without the unread dot, while the folder's unread count stays the server's number. A folder column (the account's address as a small heading only while there are two or more accounts, its folders with unread counts except on 보낸편지함, the selection gliding) beside the message list, which stacks above it under 720 px. Rows are inset like archive rows: the unread dot and a heavier sender line with the date on the trailing edge, the subject (with a paper-clip mark for attachments), a 머리글만 저장 note when only headers were stored, then a one-line snippet; 더 보기 continues the list. A search result adds its folder to the sender line, prefixed with the account's service when there are several accounts (`Gmail · 받은편지함`). The search field's leading icon is the 검색 button, and a ✕ 검색 지우기 button sits at its end while a search is shown; the quiet last-fetched line (마지막 확인 오후 3:12) and 지금 받기 sit beside it. A 지금 받기 result grows in under the toolbar for a few seconds, an account's error stays until the next one or until that account syncs again, with **메일 설정 열기** under the failed lines. The page keeps its place while you visit other pages and reads its list again in place when any sync ends. A folder whose account has never synced says 아직 받은 메일이 없습니다, one that synced and holds no mail says 이 메일함은 비어 있습니다, each with a primary **지금 받기** button (named 메일 지금 받기 for screen readers, apart from the toolbar's); a search with no result says 검색 결과가 없습니다, and a query of several words adds that no mail contains every word. The reader replaces the list (drilling in from the right): subject, 보낸 사람 / 받는 사람 / 참조(when present) / 날짜 lines, the body in the notice reader's typography, attachments by name and size in secondary text with a note that they come from the mail service (that Rhythm never fetches them is the heading's ⓘ). 받는 사람 shows the first three recipients and a 외 N명 button that expands the full list in place (접기 folds it back); 참조, when the message has Cc, uses the same three-recipient pattern with its own expansion. The reader's top row offers **`<service>에서 열기`** beside 이전/다음, which opens the preset's fixed webmail page in the OS browser only on a click. The search field's placeholder says the search stays on this device. Escape returns to the row. Without accounts, one centered state with **메일 설정 열기**. |
| 디데이 | Added by 디데이 (#785). The optional page lists user-made named countdowns, each row showing the full Korean target date and a D-day badge (`D-day`, `D-N` before, `D+N` after), with 수정 and 삭제; the list heading is 디데이 목록. 디데이 추가 (or the empty state's action) opens a small form with 이름 and a date picker defaulting to today, 추가/저장 and 취소; the form enters and leaves through `motion::presence`, focus opens in 이름 and returns to its opener or the heading, and 삭제 asks for confirmation. Upcoming countdowns come first nearest-first, then passed ones most-recent-first. With 디데이 on, 오늘 shows a **디데이** section below 오늘 할 일 with up to five rows in the same order, the remaining count when there are more, and a 디데이 페이지 열기 link; with none it says 등록한 디데이가 없습니다. |
| 설정 | Up to eleven panes, one at a time (`nav.rs` maps them to extensions), with no page title above them: 확장 기능 (the extensions in four groups), 일반 (theme, 12/24-hour clock, 초기 설정 다시 실행), 게시판 (feed status, nested board groups), 사이버캠퍼스 (계정, 강의 공지, 지금 받기, 자동 확인 while 알림·백그라운드 is on), 메일 (the accounts first with 삭제 and, only on an account that failed, 비밀번호 다시 입력 and 연결 확인, `+ 계정 추가` opening the form of 주소 and the preset's password field once accounts exist, 15분마다 메일 받기 with 새 메일 알림 nested under it), 열람실 (확인할 열람실, 자동 확인 간격, 선호 좌석, 좌석 알림), 관심사 (profile, interest chips, learning, reset), AI 분류 (공지 분류, retired models, 고급), 알림·백그라운드 (start/close, notifications, quiet hours, history; the automatic check is in 사이버캠퍼스), AI 에이전트 연결 (the command and its full form) and 데이터 및 정보 (old-notice cleanup, local data, backup/restore, about and updates). Extension panes show only while their extension is on. |

Sidebar structure, top to bottom:

- **Brand row:** the Beat mark and the word "Rhythm".
- **검색 field** (while 검색 is on): a small field with a magnifier, placeholder 검색. Return opens 검색 with the query run in the page's own field, which takes focus, and the sidebar field empties. ⌘F focuses it. The icon column has no field; a magnifier entry opens 검색 with focus in its field instead (and ⌘F does the same there).
- **Pages:** each with a 17 px line icon in the accent colour, in three groups separated by space only (no headings): 오늘, 받은 소식, 기회, 보관함 · 과제·마감, 캘린더, 디데이 · 메일, 열람실, 식단. Only a number that is a to-do gets a badge, a plain tabular-numeral count in secondary text with a screen-reader description: 받은 소식 the unread notices of subscribed boards ("읽지 않은 공지 N개"), 기회 its notices labelled 오늘 마감 on subscribed boards ("오늘 마감 N개"), 과제·마감 the open tasks of its 남은 과제 list ("남은 과제 N개") and 메일 the unread mail in every account's inbox ("읽지 않은 메일 N개"). A zero count is not shown, and a count over 999 shows as `999+` (the description keeps the exact number). 오늘, 보관함, 휴지통 and the rest show none.
- **Source list:** the boards and courses nest under 받은 소식, which carries a disclosure chevron (it starts open, and stays as left while the app runs). Each settings group (서강대학교, 공과대학, 전자공학과, 소프트웨어융합대학 …) holding a supported subscribed board is one row, in catalog order, so the list grows with groups rather than boards. Once 사이버캠퍼스 has been synced, the Cybercampus board is shown as one row per course of the synced term (sorted by name, with that course's unread count); a course row opens 받은 소식 on the Cybercampus board with the course's category chosen and is titled by the course, and a course without notices keeps its scope rather than falling back to the whole board. Choosing another 게시판 or 말머리 leaves the course. Boards outside any group (Cybercampus before its first sync) are listed under organization sub-labels (the "서강대학교 ·" prefix is removed), because board names repeat across institutions. Each row is set in under 받은 소식's name, with a small family-colour swatch and its unread count ("읽지 않은 공지 N개"); a group's count covers every board placed directly in it. A disabled source extension shows no rows; an enabled one with no subscribed boards shows one quiet row with the next step and an →: "게시판 고르기" (서강대학교 공지) or "사이버캠퍼스 연결하기", each opening its settings pane. While the list is folded, or in the icon column (which leaves the rows out), a scoped 받은 소식 marks 받은 소식 current and its badge keeps the rows' total. With 사이버캠퍼스 on and 서강대학교 공지 off there is no 받은 소식 entry, so the Cybercampus rows stand on their own after 오늘, under their organization sub-label, in the icon column too.
- **Board scope:** selecting a group opens 받은 소식 filtered to the boards placed directly in it, not its nested groups (the 게시판 select's "<group> 전체" option). The page title becomes the group name with "서강대학교 공지 · 받은 소식" below it. When the group has two or more subscribed boards, a row of `.chip` buttons above the filters ("전체", then each board; `aria-pressed` on the chosen one) narrows it to one board, whose name and "<organization> · 받은 소식" then title the page. The group row, not 받은 소식, stays marked current either way. An ungrouped board row scopes to that board the same way.
- **Bottom:** the sync line, then 휴지통 and 설정. The sync line is hidden while every source of the subscribed boards was checked recently without an error; it speaks only when there is something to say. While a sync runs (the Cybercampus job or the feed) it shows "가져오는 중…" beside the activity spinner, with " · N쪽" or " · 게시판 N개" while Cybercampus collects. A failed last check (the feed's, or Cybercampus's) shows "가져오지 못함"; a stale one names its source, "공지 확인 오늘 HH:MM" or "사이버캠퍼스 확인 M월 D일" (the feed first when both are), both with the warning icon; a source never checked shows "아직 받지 않음". The feed is stale after two hours; Cybercampus only while the scheduler checks it by itself, after twice its interval and at least two hours, since a Cybercampus checked by hand is as fresh as the user made it (#769). Each is a link to the settings pane that shows that source. When the counts, boards or sync status could not be read, on any page, the line reads "목록을 새로 읽지 못했습니다 · 다시 시도" and reads them again (오늘 keeps its own error line too). A read refused by backup, restore or update maintenance is a wait, not a failure: the line then says "백업·복원 또는 업데이트가 끝나면 다시 시도합니다." as a plain status, with no icon, link or retry, and the reads run again once maintenance ends. In the icon column each state shows as an icon (the warning icon, or the info icon for a never-checked board and the maintenance wait; the spinner while running) with its text in the tooltip, on hover and on keyboard focus.
- **Keyboard:** the entries (the pages, the source list's rows, the sync line's link, 휴지통 and 설정) are one tab stop, the current page's entry: ↑/↓ move between them, Home/End jump to the first or last, → opens the source list on 받은 소식 and ← folds it (from one of its rows it first moves to 받은 소식), and Return opens the focused entry. The tab stop follows the arrow keys until the page changes. The 검색 field is its own tab stop before them.
- **Window title:** the current page's name and the product, "받은 소식 — Rhythm": a scoped 받은 소식 names its board, group or course, and 설정 its pane. The title bar itself is the platform's (a transparent title bar is a separate design change).

The page header is the view title (26 px) alone, followed on 검색, 기회, 과제·마감, 식단, 디데이 and 휴지통 by the page's ⓘ (`<page> 설명`, the [Title-Only Rule](#settings)); 과제·마감 has a toolbar under the title with `마지막 확인 <time>` (or `아직 받지 않음`) on the left and an outline `지금 받기` on the right, and its progress or result grows in under the toolbar. On Today a line below it gives only the date (#588). There is no eyebrow, caption, header note or footer.

A page change scrolls the page column to the top and focuses it. Each list starts without filters, drops answers older than the newest request and returns visible focus to the opened row on reader close, or to the list heading if that row disappeared. A page past the last after a state change shows the last page instead, including after late automatic read writes.

The notice and mail readers offer 이전 and 다음 controls when opened from a list. They follow its visible order and load adjacent pages as needed; returning to the list focuses the last opened row when it is still present. A notice opened elsewhere has no list navigation.


### Words

One name per concept (#742, user decision D1). `glossary_tests.rs` fails when a word from the right column appears in a Korean string literal of the app or of core (its allow list says why each exception stays).

| Concept | Use | Instead of |
| --- | --- | --- |
| Every notice the app holds | 받은 공지 | 보관된/보관한 공지, 로컬 공지 |
| Saved notices; the verb | 보관함 (page); 저장 / 저장 해제 / "저장을 해제했습니다." | 보관함에서 해제 |
| Mail's Archive folder | 보관 편지함 | 보관함 |
| A notice board; a board's own category | 게시판; 말머리 | 정보원; 게시판 분류 |
| Source extensions as a group (확장 기능) | 받아 볼 소식 | 정보원 |
| Cybercampus | 사이버캠퍼스 | eClass |
| Seats | 열람실, 열람실 미니 창; verb 확인 | Studium, 조회, 미조회 |
| Interests; 관심 있어요/없어요 marks | 관심사; 관심 표시 | 관심 분야, 관심 주제, 피드백 |
| Cybercampus assignments | 남은 과제 / 지난 과제; 할 일 only for calendar todos | 해야 할 일 |
| Make a todo from a date or task | 할 일로 추가 | 캘린더에 추가 |
| Download | 내려받기 | 다운로드 |
| Fetch now (notices, mail, 사이버캠퍼스) | 지금 받기; seats keep 지금 확인 | 새로고침, 가져오기 |
| Reread local state | 다시 확인 | 새로고침 |
| Never fetched | 아직 받지 않음 (seats: 아직 확인하지 않음) | 아직 가져온 적 없음, 아직 가져오지 않음, 미조회 |
| Last fetch | 마지막 확인 <time> | 마지막으로 받은 때 |
| On this device | 이 기기 | 로컬 |
| A notice changed by the school | 수정 기록 | 보관 이력, 수정 이력 |
| Retry; pause | 다시 시도; 일시 중지 | 다시 불러오기, 다시 확인; 일시정지 |
| Open-settings button | "<pane> 설정 열기" + → | 정보원 설정하기, 확장 기능 열기, 관심 분야 설정, … |
| Settings panes | 관심사, AI 분류, 게시판 | 개인화, AI |
| Implementation words | 피드 → 공지 / 새 공지 (the 공지 피드 group is 공지 받기); 수집 → 받은 때 / 가져오는 중; 임베딩, 무결성 → removed or 파일 확인 정보 | 피드, 수집, 임베딩, 무결성 |

Counts of notices use 개, never 건. Status words say what happened in plain words (제출 전, 확인할 수 없음, 조건에 맞지 않음, 첨부 자료 일부 없음), not a 미- compression. Errors that ask for an action end in "-해 주세요". A busy label is 처리 중… when nothing more specific fits.

## Personalized Today and memory

Today requests a bounded set of recommendations from Rust/SQLite. Recommendations never require a model and opening a notice does not start inference.

Presentation. When 앞으로 7일 is on, the centre column leads with **오늘 할 일**: overdue undone todos first (each with its original date as its mark and a completion checkbox), then today’s open Cybercampus deadlines, undone todos and found notice deadlines in one time order (timed entries by wall-clock time, date-only or untimed ones after them; a finished todo after open work). Every todo row has a checkbox that completes it through the calendar, and its meta line is the reminder or the memo’s first line. A one-line **할 일 추가** field under the agenda adds an untimed todo for today on Enter or 추가, keeps focus, and clears for the next one. A quiet campus glance shows the next available meal and the selected reading room’s last observation when their extensions are on. Meal categories use fixed hour boundaries, not published serving times; the seat count carries its source time. The centre column then holds **나를 위한 소식** as one-line inset rows separated by hairlines, like Mail. Each row shows the unread dot and the title (heavier when unread, truncated with an ellipsis and given in full as a tooltip), with the board's family swatch, the source and a short publication date ("M월 D일", with the year only when it differs) on the trailing edge. Reasons, categories, classifications and saved state are not shown on Today (user decision, 2026-11-07); the backend still returns the reasons. The feedback chips **관심 있어요 / 관심 없어요** take the place of the board and date while the row is hovered or contains focus; the meta keeps a minimum width so swapping never reflows the title. When feedback is set, the meta starts with an accent "관심" or "관심 없음". The same controls appear in the reader and can be reversed in either place. With 디데이 on, a **디데이** section under today's agenda lists up to five countdowns (upcoming nearest first, then passed most recent first), each with its target date and D-day badge, the remaining count when there are more, and a 디데이 페이지 열기 link; with none it says 등록한 디데이가 없습니다. When profile and interests are empty and the returned publication dates match the newest subscribed notices, the heading is **최근 공지** with **관심사 정하기**; otherwise it remains **나를 위한 소식**. At 800 px or narrower the board name moves to the notice title’s tooltip.

A trailing **앞으로 7일** pane on the right edge of the window (`clamp(360px, 34vw, 520px)`) lists the seven days starting tomorrow. Each day lists open Cybercampus deadlines, todos, academic calendar events and notice dates in one time order (timed entries by wall-clock time, date-only or untimed ones after them, ties in that kind order; the same order in the calendar’s day panel); a todo row carries a completion checkbox; an empty day takes only its label and exposes "일정 없음" to accessibility, but only when every layer loaded: a failed read shows "일부 일정을 불러오지 못했습니다." with 다시 시도 at the top of the pane instead. An academic calendar event (학사 일정, #319) has a double `--secondary` bar, a soft "학사" mark, the title and "학교 학사 일정" (after its span when it covers several days), and opens the calendar on that day; in the calendar's month grid it is an entry with a 3 px double `--secondary` left border, and the calendar's 표시 popover has its own "학사 일정 표시" switch with a note when 서강 공지 is off. A deadline is an event with a 3 px accent bar, a soft accent "마감 HH:MM" mark (just "마감" for a date-only deadline), the task title and the course name, plus "지각 제출 가능" when the deadline passed but the late window is still open. Only unsubmitted tasks whose deadline or late window is still ahead appear, and only while the Cybercampus board is subscribed (as with the 과제·마감 navigation item); choosing one focuses and scrolls to its row in 과제·마감, with a brief accent fade. Day labels link to their date while 캘린더 is enabled. Dates found in notice text (every date of a saved notice, plus the deadlines of subscribed boards' notices while the calendar toggle is on) appear on the matching day, a multi-day date on every day it covers, with a dotted grey bar, a "마감"/"시작"/"일정" mark with the time when known (a multi-day date shows its times in the meta instead), the notice title, and a meta line of the label found before the date, the span ("10월 27일 오후 1:00 ~ 29일 오후 5:00") and "원문 확인"; dates after the window appear under **이후 공지 날짜** (at most five, the mark prefixed with "M월 D일 ·"). The calendar uses the same rows in its day panel, in the same time order with finished todos last; a todo added from the reader or 과제·마감 returns to where the person started. Its toolbar's 표시 popover holds "모든 공지의 마감 표시", whose ⓘ says that found deadlines carry a risk and should be checked in the original, and "학사 일정 표시"; toggling either gives no other message. The month grid shows at most two entries per day and +N, wraps each entry to two lines, shows a notice date's found label instead of its title, marks a todo with an empty circle or a check, and puts finished todos after open ones. In the day panel a todo's title opens its edit form, which carries 삭제; Escape closes the form, and Return on the selected day opens it. A todo's 알림 field shows a short caveat only when a reminder cannot be delivered, with 알림 켜기; the field's ⓘ explains that reminders go out while Rhythm is open and that one missed while it was closed goes out on the next run when it is still before the todo's time. A footnote says found dates can be wrong and should be checked in the original.
Archive rows show the AI category as a word in the meta line, once when it equals the board category; their accessible description says "AI 분류 <category>" and notes low confidence. The reader labels the classification separately as "분류 · <category>" and notes low confidence.

Below 1100 px the week pane stops being a separate pane and follows the picks in one column. With 나를 위한 소식 off, the week is the main column at every width.

With no profile or interactions, Today labels the list as recent notices before personalization and links directly to interest settings. The received-news list and search continue to expose the full archive. Ranking signals, weights and the source cap are specified in [Architecture](ARCHITECTURE.md#personalization-and-ranking).

Profile entries and explicit topics are clearly separated from learned topics (learning rules: [Architecture](ARCHITECTURE.md#personalization-and-ranking)). Settings displays the evidence count/action, allows editing a learned topic as explicit, deleting it, disabling learning or resetting personalization. These operations do not change subscriptions, saved state or archived content.

Ranking reasons come from the exact scoring signals, never from free-form model output.

## Archive list and search

Notices use restrained list rows rather than a dashboard of colored cards. Titles lead, followed by source, publication date and category. In 받은 소식, 검색, 기회 and 보관함, a reachable source name links to its board in 받은 소식 and appears as plain text when the list already shows that board's scope. Unread state uses both a dot and accessible text; the save and read buttons name the action they perform ("저장 해제", "읽지 않음으로 표시") and expose no pressed state that could contradict that label. Constant-label toggles (interest feedback, theme) expose a pressed state as toggle buttons (gpui-component's `toggled`). Missing resources receive a visible note without implying the text is unavailable.

Source/category selectors and publication-date order apply to actual local records. The search page adds 관련도순 as its default order while a query is submitted, and the select names the order actually used; meaning-only rows reuse the secondary 11px note style, and a footnote under the field mentions meaning matches only while they took part. Inbox adds an unread-only control. Search runs on explicit submission, not a remote suggestion service. The query field's placeholder reads `제목과 본문에서 검색 · 이 기기 안에서만 찾습니다`, and its ✕ (지우기) clears the query and lists everything again, as does deleting the text. What it can match is the 검색 설명 ⓘ; that whitespace-separated terms must all occur shows only as the line of an empty result for a query of several words (`띄어 쓴 검색어는 모두 포함된 공지만 찾습니다.`). 기회 keeps one visible line, that deadlines are found dates and can be wrong; how it classifies and orders is its ⓘ. 휴지통 has no page note; what trashed notices do is its ⓘ. Highlighting renders escaped text and `mark` elements, never arbitrary search-result HTML. Lists use 30-row pages, guard pending save writes and announce loading/result/empty status without dialogs. Removing the final item from a later page never implies the entire archive is empty.

Empty states distinguish: no extension for Today yet (one centered state with **확장 기능 열기**), no archive yet, no saved notices, no matching filters and load/search failure. They offer source settings or a clear retry when appropriate. A loading indicator is not a success count; a failed response does not fabricate an empty completed import. A list heading shows no count until a read has succeeded; when the first read fails, the error takes the empty state's place (**공지를 불러오지 못했습니다**, the error, **다시 시도**), while a later failure is a line above the rows it leaves in place.

## Reader and resource recovery

The reader shows the source, title and metadata including a found deadline above its actions: **학교 원문 열기** ↗ (hidden if the original was removed), **저장** / **저장됨**, **읽지 않음으로 표시** and **휴지통으로 이동**. It shows no all-clear status or collection-time footer. A feed notice shows its excerpt while the full body and files load; failures retain the excerpt and retry. When its source is off, it explains why the body cannot be fetched and offers **확장 기능 설정 열기** →. An unsupported body offers **학교 원문 열기** ↗ in its place. A changed or removed original keeps its visible caveat. Opening attempts to mark the notice read; a failed write gives non-blocking feedback. **수정 기록** names the latest version and keeps read/saved state on the document. The interest question follows the body only while recommendations are on. **공지 속 날짜** comes before **첨부 파일**, with each date on one line and a visible caveat to verify dates in the original. Attachments show size and a state only when not stored; failed inline images appear there for retry, and MIME and hashes are not displayed. **비슷한 공지** names its AI origin and links each title. A trashed notice retains 복원 and 영구 삭제. Board and calendar-day links appear only while reachable.

The reader is a restricted local document surface, not an embedded live school page. It preserves useful headings, paragraphs, emphasis, scientific subscripts/superscripts, lists and tables without school navigation, scripts, forms or styling. Original fetched JSON/HTML is stored for archival purposes but is never injected directly. Local images come only from integrity-checked raster data URIs; unavailable images become explanatory placeholders. There is no remote-image fallback. Repeated inline occurrences share one local image validation per render; obsolete renders stop reading subsequent resources. Released archives with an attachment-role inline raster remain supported through the same backend integrity/format boundary.

Body text and linked resources have separate status. The resource section shows the original filename, size and a state when the file is not stored. **저장 폴더에서 보기** reveals a verified local file without executing it. **다시 내려받기** is an explicit network action, disabled when the extension is off or another resource job is running.

A persisted `downloaded` label is not proof the file still exists. Observed local-read/reveal failures are tracked per resource, override the success label and remove the reader's “all stored” claim. Metadata refresh alone does not erase that error. Successful local validation can clear it; retry remains available even for a formerly downloaded file. Missing/corrupt bytes must not silently cause remote retrieval.

External links carry a visible external marker and open through the OS browser only after activation. HTTP(S) link metadata is not automatic-download permission. Esc returns to the list unless a select is being operated; native controls, heading focus and status/alert feedback support keyboard use.

## Source subscriptions and collection

The extension switch represents persisted opt-in, not a background scheduler. Enabling **서강대학교 공지** starts the feed sync and reveals the 게시판 pane: 공지 받기 (one `마지막 확인 …` line beside an outline **지금 받기**, the stale warning carrying the feed's time, and **요즘 새 소식을 받지 못한 게시판** with one row per failing board, `<board> · <date> 이후 소식 없음`; an offline result is a quiet note) above the board manager, where the public boards appear in nested group cards with the chip picker (see [Settings](#settings)). **원문 수집 미지원** sources, when the catalog has any, sit behind one "지원하지 않는 게시판 N개" disclosure as dashed, disabled tiles, never optimistically labeled working. Subscribing filters what the lists, recommendations and notifications use; it starts no request.

Public boards have no collect controls: a failing board's chip carries a warning mark (with a screen-reader description) and is the only one with the round ⓘ status button; its popover shows the board's collector health from the last accepted manifest (whether it is normal, consecutive failures, the last success time and whether its history is complete). A healthy chip is the toggle alone. A banner above 받은 소식 says when the feed has not been updated for more than three hours or needs an app update; received notices stay readable either way.

**과제·마감** has a toolbar with the last successful check (`마지막 확인 …`, in the sidebar's wording, or `아직 받지 않음`) and **지금 받기**, which runs the Cybercampus job: its progress shows under the toolbar, a success shows `과제와 마감을 최신 상태로 바꿨습니다.` for five seconds and folds away, and a refusal or failure stays as an alert until the next try. Rows are inset like archive rows, with the section heading and history disclosure on the same 22 px inset as their titles. The meta line holds the course, week, the deadline in the shared wording (danger within 24 hours while open, muted once passed), the late window and only progress that says more than "not submitted" (open rows omit 미제출, 미완료 and 제출 전; history keeps them). The course name links to its 강의 공지 while the Cybercampus board is subscribed. `할 일로 추가` sits at the row's trailing edge and is revealed on hover or while keyboard focus is in the row. Before the first successful check the empty state says `사이버캠퍼스에 연결하세요` with `사이버캠퍼스 설정 열기 →`; after one with nothing this term it says `이번 학기 과제가 없습니다`.

Cybercampus keeps **지금 받기** in its own pane: it checks the current term's course notices and tasks as one cancellable job, the collection bar shows the current step and real progress counts, and its popover shows one state line (state and collection history), the last attempt and last success times, the last error, and its skipped notices named by title with 원문 열기 (a row recorded before schema 50 keeps its number); it shows no recent-attempt counters and no URL. Limited, interrupted or failed work is not labeled complete.

A notice whose official body is only an iframe keeps its metadata and original fetched representation with empty sanitized body fields; the iframe is never fetched or rendered. The reader explains that the body is unsupported and offers to open the original in the browser. Such an observation never replaces an existing readable revision. When the iframe is the school's PDF viewer, the reader instead shows the PDF's extracted text, led by a note that tables and layout are in the attached PDF, and lists the PDF among the attachments.

Disabling requests cancellation and waits for in-flight manual work, hides source controls and leaves stored text, resources, search and saved items accessible. Scheduler work is limited to enabled supported subscriptions and incremental collection, and stops when its extension/source eligibility is disabled. App-close-to-background is opt-in and requires a working tray; login launch and hidden login launch are opt-in. The scheduler is an in-process timer, not an OS service or wake alarm: no collection or notification processing occurs while the computer sleeps or after app exit. Actual sleep/wake catch-up behavior is not verified. AI analysis remains available for downloaded records when the extension is disabled.

## Lifecycle, scheduled synchronization and notifications

Settings puts lifecycle and scheduler controls and event policy and history together in the **알림·백그라운드** pane, shown while that extension is on; each part saves by merging into freshly read settings so neither undoes the other. All lifecycle/scheduler/notification defaults are off. Close-to-background hides only when tray setup succeeded; otherwise closing quits. Login registration is changed only by explicit user action and checked against OS state. Hidden startup affects the OS login launch, not ordinary app launch.

The automatic check controls only the Cybercampus task; public boards arrive through the feed sync, which they do not control. It lives in the 사이버캠퍼스 pane under **자동 확인**: **자동으로 확인** and **확인 간격** (15, 30, 60, 120, 240 or 720 minutes; 30 for a new profile), shown only while both 사이버캠퍼스 and 알림·백그라운드 are on. There is no pause or status row. Saving a Cybercampus login also subscribes 강의 공지. Cadence, intervals and sleep behavior: [Architecture](ARCHITECTURE.md#synchronization-scheduler-and-lifecycle).

Notification sensitivity modes are **important**, **interested** and **all**, with optional quiet hours (thresholds, exclusions and defaults: [Architecture](ARCHITECTURE.md#notifications)). Multiple events may appear as one digest. Event history is local and contains links to archived revisions, statuses and policy/error reasons, not copied bodies. OS-facing notification text includes the board label and notice title. Everywhere a notice names its board (lists, picks, week pane, reader, similar notices, notifications, failing-board notes) the label is "<unit> · <board>" (사학과 · 공지사항; main-site boards 서강대학교 · 공지사항), because dozens of boards are just 공지사항.

Permission status and permission requests are separate from the in-app switch, except that on macOS turning **알림** on while the permission is still undecided sends the permission request in the same press; a request is only ever sent from an explicit press. The permission row shows the state and recovery instruction; a 권한 요청 button (accessible name 운영체제 알림 권한 요청) appears only while an unanswered request is waiting, and the pane rereads the permission when the window becomes active instead of offering a refresh button. When the native status/request API is unavailable, Settings says so and disables the request rather than implying authorization or delivery. Notification history shows sent (보냄), opened (알림을 열었음), deferred and failed events; suppressed notices stay behind **알리지 않은 공지도 보기** and read 알리지 않음 · 알림 기준보다 낮음. It never claims delivery was confirmed; dismissals and expiry are not represented as clicks.

On macOS, permission is requested only from an explicit press: turning **알림** on while the permission is still undecided, or **권한 요청** (accessible name 운영체제 알림 권한 요청) while a request waits unanswered. Windows has no prompt: notifications can be enabled only when Windows settings allow them, and **시험 알림** (시험 알림으로 연결 확인) sends one test notification. Linux has no prompt either: notifications can be enabled only while the desktop's notification server answers. Notification history shows the ten most recent visible items with **모두 보기** for the rest, hiding suppressed rows behind **알리지 않은 공지도 보기**. AI does not run to prepare notifications. What has been observed natively is in [the roadmap](ROADMAP.md#verification-status).

## Local intelligence surfaces

The AI pane is about the one offered model, the local embedding classifier. **공지 분류** leads it, with one ⓘ on the group heading (학교 게시판 공지는 모델 없이도 분류됩니다…), a **분류 모델** row whose state line is the state only (설치하지 않음 · 내려받기 … without one, download progress with **중단**, 파일 확인 중, or the live classifier state such as 켜짐/꺼짐), its provenance ⓘ (model name, repository, license, and size or download and memory needs), an explicit **분류 모델 설치** / **이어서 설치** / **다시 설치**, and once installed a separate **새 공지 자동 분류** row with its switch, **분류 모델 삭제** and, after a failure, **분류 다시 시도**. There is no retirement footnote and no per-run count. Nothing downloads without its button.

Summary models a profile still has (retired catalog entries or external references) are listed under **더 이상 제공하지 않는 모델** with their ownership and size, a line saying they are no longer used, and only **모델 삭제** / **참조 해제**. The section is absent when there are none. Managed deletion asks for a second confirmation in place, and offers **파일을 남기고 목록에서 제거** for an inaccessible folder; reference removal never deletes external bytes. Only one confirmation is open at a time.

A collapsed **고급** area holds only the model installation folder with its free space; it opens by itself when the model folder reports an error. Platform-specific wording (menu bar vs. notification area, permission prompt vs. connection test, DMG vs. installer updates) follows the platform the app was built for.

**모델 설치 폴더** has a native folder chooser and **기본 위치로 되돌리기**. The displayed path and free space refer to future downloads; existing models and interrupted downloads keep their original destination. Folder changes never move or delete weights.

The classification appears as a category word in list row metadata and next to the reader metadata, labelled separately from the board's own category in the accessible description. The reader lists **비슷한 공지** from stored vectors, and the list folds cross-posts under one row. All of it disappears while the AI extension is off; the stored rows stay. There is no generated text, conversational transcript, glowing AI decoration, personalized “you must do this” claim, automatic calendar action or notification. Model and native-quality verification is separate from UI implementation; see [AI evaluation](AI_EVALUATION.md).

## First-run setup

The setup flow replaces the whole shell (no sidebar) for a profile whose `onboarding_completed` flag is off, and reopens from **설정 → 일반 → 초기 설정 → 다시 실행** or the empty-archive guide on Today. One centered column, at most 600 px wide: the brand row, the step list, one connected row that never wraps (filled checks on passed steps, the current one ringed in the accent with its name beside it and exposed as selected, later steps as numbers whose names stay in the accessible text and a tooltip; the line before each reached step fills with the accent), a 26 px level-1 heading with one short secondary line below it, the step's content as ordinary grouped rows, and a footer hairline with **나중에 설정하기** (it ends the setup) on the left and **이전 / 다음** (or **시작하기** on the last step) on the right. Each step change focuses its heading.

Steps: 시작 (theme, clock format, automatic update check in keyed builds) and 기능 (확장 기능's four groups without the `설정 →` links, all off on a new profile) come first; then only the steps of the chosen extensions, in this order: 게시판 (the board chip picker), 사이버캠퍼스 (its login, board and, while 알림·백그라운드 is on, 자동 확인), 관심사 (profile, suggested interest chips and explicit interests), AI 분류 (one classification-model tile with an explicit outline **설치**, so 다음 stays the one primary button, progress, or 설치됨; the summary row reports its state), 백그라운드 (start/close), 알림 (switch, OS permission, sensitivity, quiet hours); 완료 lists the chosen extensions by name and rows only for those (an optional **지금 받기** needs a source extension; **알림** and **자동으로 확인** appear only while 알림·백그라운드 is on, the latter only while 사이버캠퍼스 is also on); while a source extension is on and no board is subscribed, 구독한 게시판 reads 없음 in the danger colour with the warning mark and a **게시판 고르기 →** link back to the 게시판 (else 사이버캠퍼스) step. The current step is tracked by id, so switching extensions on the 기능 step updates the progress list in place. The steps reuse the Settings panes in their `compact` form, which leaves out history, learning and reset; each pane is made when its step opens and dropped when it closes, so background and notifications each read a fresh proactive snapshot. Every control saves immediately through the same core call as Settings, so leaving midway keeps what was chosen. Nothing starts network work, a model download or OS registration without its own button. Finishing and 나중에 설정하기 both set the flag; rerunning never clears it.

## Settings

Settings follows macOS System Settings: a pane list on the left and one pane on the right, so a setting is found by choosing its pane rather than by scrolling. The pane list is a list of buttons with icons in the accent colour and `aria-current` on the shown pane. Each pane has one 20 px/700 heading; opening a pane from elsewhere (setup banner, update banner, sidebar board rows, Today's interest link, a grouped notification) focuses that heading or the named section heading. That heading is the page's level-1 heading: a settings page has no page title of its own, since the highlighted 설정 row already says where you are. The 설정 entry (the sidebar row, ⌘, and 설정…) opens the last pane shown in this run, kept in memory only, or 일반 on the first visit and once that pane is gone.

**확장 기능** is the hub of the extensions, in four groups: 받아 볼 소식 (서강대학교 공지, 사이버캠퍼스, 메일), 오늘 화면 (나를 위한 소식, 앞으로 7일), 페이지 (검색, 보관함, 캘린더, 디데이, 열람실, 식단) and 연결과 자동화 (AI 분류, 알림·백그라운드, AI 에이전트 연결), each in core's order, under one footnote, 꺼도 공지와 설정은 지워지지 않습니다. A row is the name, a short noun line (none for 검색 and 보관함) and the switch; 메일's and AI 에이전트 연결's promises (read-only, nothing changed or sent) sit in their ⓘ. While an extension that owns a pane is on, its row carries a `설정 →` link that opens the pane. While neither 서강대학교 공지 nor 사이버캠퍼스 is on, the features that show what a source brings in (검색, 보관함, 나를 위한 소식, 앞으로 7일, AI 분류) are dimmed with the line 서강대학교 공지나 사이버캠퍼스를 켜면 쓸 수 있습니다; they still switch. While 식단 is on and 서강대학교 공지 is off, 식단's line says 식단은 서강대학교 공지와 함께 받아 옵니다. beside a **서강대학교 공지 켜기** button.

Content sits in **grouped rows**: rounded 10 px groups on `--pane` with a `--line` border, rows at least 46 px tall separated by hairlines, the title on the left (13 px/500) and one control on the right. Small group headings (13 px/650) sit above groups. A row carries a second line (12 px, `--secondary`) only for live state or a recovery instruction, never for explanation.

**The Title-Only Rule.** Rows, tiles, buttons and pages show a title, not a description. An explanation a person may need (what a switch does, how a page orders or finds things, a limit) goes in an ⓘ button beside the row's title or the nearest page or section heading, which opens a light-dismiss popover named "<title> 설명"; a sentence that only restates the controls is dropped. Visible text is limited to live state, errors and caveats that change a decision: found dates can be wrong, AI can be wrong, notifications are not guaranteed, results are stale. Those caveats stay short and in view, as do confirmation dialogs (unchanged wording), permission recovery steps and destructive-action consequences. The rule holds on every page as in Settings (#742); 오늘's week pane keeps the found-date caveat in view.

Popovers (gpui-component's, framed by `settings/widgets.rs`) sit centred under their button (above it when there is no room), except the ⓘ of a page or section heading, whose popover opens to the right from the button so it never covers the sidebar; they close on Escape or an outside click, and return focus to their button. They also hold detail views: a board's status and per-board actions, a model's provenance and paths, and the interest editor.

- **Board tiles ("light bulbs").** An unsubscribed tile is white with a hollow ring; a subscribed tile is lit, `--accent-fill` with white text, a filled check mark and a small accent shadow. The check mark and `aria-checked` carry the state, not colour alone. Unsupported tiles are dashed and disabled.
- **Board groups.** Public boards sit in top-level group cards (the catalog hierarchy: 서강대학교 › 단과대학 › 공과대학 › 기계공학과 …; categories 단과대학, 대학원, 행정·지원 and 연구소, then one group per unit). A card header shows its name, `구독 n/N` (effective subscriptions in its subtree) and a `.switch` named "<group> 전체". Inside, an expanding chip picker (Spotify-style) flows its chips in wrapping lines: category chips ("<group>, 구독 n/N", `aria-expanded`, a `n/N` count and a chevron that turns down while open) and the group's own board chips. A category chip is open exactly while its group is on: opening puts its sub-category chips and its own board chips on their own line under it, indented 16 px with a small path label line naming the opened category (`공과대학`) and a hairline before the next sibling category, and the later chips glide along (see chip motion below); a deeper open category indents its children again. Opening a group that is off turns it on (restoring each board's own pick), and closing a category turns its group off, keeping the picks. There is no separate off state or switch chip. A group that is on starts open when a board below it is picked, so the profile's picks stay in view; one without picks starts closed and opens without a save. An open category is coloured by depth, darker for broader: deep navy (`--accent-fill` mixed 55% with `#001433`, white text) for the first level, mid blue (`--accent-fill` 40% over `--surface`, `--text`) for the second, the light `--soft` tint with accent text for the third and below; closed categories stay plain. A board is one pill: the toggle (`aria-pressed`, a leading plus that becomes a check when subscribed, a warning icon for a failing board, and only then the round status (info) button at its right edge that opens the popover); a subscribed board is the plain `--accent-fill`, so it never reads as a category. A healthy board has no status button beside its toggle. Chips use `aria-disabled` while a change saves, so focus stays on the pressed chip, without dimming. Ungrouped boards, unsupported boards and the 사이버캠퍼스 pane keep the tiles above.
- **Board filter.** Above the public boards, a small search field named 게시판 찾기 (placeholder 게시판이나 학과 이름) narrows the pane as the person types. A board stays when its name, its organization or the name of any group around it contains the text, ignoring spaces and case, so 기계 finds every board under 기계공학과. Cards, categories, organizations and unsupported boards without a match leave. While the filter has text, every category that is on and holds a match shows open (opening it saves nothing), and one that is off stays closed, because opening it would turn it on. Counts (`구독 n/N`) stay those of the whole group, and nothing found reads 찾는 게시판이 없습니다. as a status line. The filter is not saved.
- **Model tiles** use the selection grammar instead: the chosen model gets `--soft`, a 2 px accent outline and "사용 중".
- **Suggested interests.** Above the 관심 row, a 추천 관심사 row of chips (`settings/interest_picker.rs`, a built-in topic tree) offers broad topics (장학금, 취업·채용, 인턴십, 공모전, 연구, 교환학생, 학사, 행사, 봉사활동, 창업). Pressing one saves it as an explicit positive interest (priority 3) and inserts its narrower chips right after it (see chip motion below); a narrower chip may open again. Pressing a selected chip removes that interest without a confirmation, since one tap brings it back. A chip is selected when an explicit positive interest has its name or alias, and open while it or a chip below it is selected; a topic set to 관심 없음 shows its chip inert. Narrower chips are dashed until picked. An interest a chip represents is not repeated in the 직접 추가 row. It appears in Settings and on the setup 관심사 step.
- **Chip motion (both pickers).** A chip never changes size when toggled: weight stays the same and a board swaps plus for check at the same size, so a toggle alone never reflows the row. Inserted chips fade in over 160 ms (ease-out; GPUI has no element scale), removed chips leave at once with no exit transition (an exit fade would hold their space and make the row snap when it ends), and the remaining chips take their new places without animation. A save in flight dims nothing. Under reduced motion they still fade in, since they do not travel.
- **Interest chips.** The **직접 추가** and **관심 없음** rows hold explicit interests as pill buttons, each followed by a dashed "+ 추가" field (Enter adds with priority 3); the positive row holds only explicit interests that no 추천 관심사 chip represents. 학습됨 holds learned interests as dashed pills. A chip opens its editor popover: name, aliases, a 1–5 priority and direction segmented control, then **저장** (learned: **직접 입력으로 저장**) and **삭제**. A draft typed while a save is in flight is kept.
- The profile is two rows, **학과** and **학업 단계**, each a select that saves on change. 학과 offers 선택 안 함, then the catalog's college, department and graduate-school names; 학업 단계 offers 학부 1학년 through 학부 4학년, 대학원 and 선택 안 함. A stored free-text value that matches no choice shows as its own selected choice. There is no university field.

Row controls wrap below their title whenever they do not fit.

**설정 › 메일** (#742 B17, C8b) puts the accounts first: address, service and last check (or 메일 받는 중… while the first sync after adding runs), an error line, and 삭제; only an account whose last check or sync failed offers 비밀번호 다시 입력 and 연결 확인. 비밀번호 다시 입력 opens an inline masked field with that preset's password label, 저장 and 취소; 저장 empties the field at once, a refusal keeps the form open with the error and focus in the field, and a success closes it, announces 메일 서버에 연결했습니다. and moves focus to the 계정 heading; 취소 returns focus to the button. `+ 계정 추가` opens the add form once accounts exist (with no accounts it shows at once), with 취소 to close it. There is no service choice: the domain of 주소 picks the service, its guide is the one visible help line once the domain is known, and the password field takes that preset's label. After 추가 the save notice says `메일 계정을 추가했습니다.` with **메일 보기**, and the new account's first sync starts right away. The 메일 받기 group nests 새 메일 알림 under 15분마다 메일 받기 and disables it while automatic sync is off; the global-notifications dependency line appears only while delivery is blocked, with **확장 기능 설정 열기** or **알림 설정 열기**. Actions on one account disable only that account's buttons, and each switch saves independently. Two short footnotes keep the local-only/no-backup/no-classification/password-storage facts apart from the read-only/local AI-agent facts.

**설정 › 사이버캠퍼스** (#742 C5) orders 계정 → 강의 공지 → 자동 확인: the eClass login form comes first, then the collect bar (지금 받기, 자료 모두 내려받기) and the lit 강의 공지 tile, then 자동 확인 while 알림·백그라운드 is on. 자동으로 확인 saves at once (and clears the former pause flag); 확인 간격 is a select of 15, 30, 60, 120, 240 and 720 minutes disabled while the switch is off. Saving a login also subscribes 강의 공지 and refreshes the tile; a refused login changes no subscription. The pane has no pause or scheduler status row, and its title is the only 사이버캠퍼스 label (no organization heading above the tile). The **알림·백그라운드** notifications card has an **알림** heading; the 방해 금지 시간 switch sits on its title line and the two time fields appear only while it is on. The plain 일시 중지 control is gone, and a profile paused before the upgrade resumes (migration 051).

**설정 › 열람실** (#742 C7) holds every seat-check setting, so the page stays an answer. 확인할 열람실 is one row per catalog room with the capacity muted (`전체 N석`) and a checkbox named `<room>, 전체 N석`; toggling saves at once, the last checked room's checkbox is disabled so at least one stays, and the whole set is disabled while a check runs. 자동 확인 간격 is a select of 2, 3, 5, 10, 15, 30 and 60분 (`N분마다`) that saves on pick; a saved value from before the presets stays one extra choice until the person picks a preset, and the row's detail is the live automatic-session state. 선호 좌석 has a 설정할 열람실 select (changing it saves the shown room without a request) and a 200 px 선호 좌석 번호 field whose **선호 좌석 저장 / 선호 좌석 변경 취소** buttons appear only while the text differs from the saved list (Enter saves; saving confirms with the shared settings save notice); the 빈 선호 좌석 status shows only while favorites exist. 좌석 알림 shows the condition controls only while 이 열람실 좌석 알림 is on; the checkbox and 알림 조건 select save on change, and the typed 최소 빈 좌석 수 has **알림 조건 저장 / 변경 취소** only while edited. The alert caveats (first match only, quiet hours, three per ten minutes, the seat can fill) sit in the section's ⓘ, with the quiet-hours range while that switch is on. A blocking policy line appears only while the alert is on and something blocks delivery, beside its fix button (확장 기능 설정 열기 when 알림·백그라운드 is off, 알림 설정 열기 when global notifications are off or the permission is missing or unset); the OS permission is reread when the window becomes active, and healthy or loading states say nothing. Explanations sit in ⓘ; no footnote restates the controls.

**설정 › AI 에이전트 연결 and 데이터 및 정보** (#742 B20): AI 에이전트 연결 has a 명령 group with the launcher row (`<name> 명령`) and 전체 명령. One ⓘ on the 명령 heading says the agent only reads and asks Codex users to name Rhythm; the launcher row shows 설치됨 or its problem line with the launcher path in its ⓘ, and 전체 명령 shows the command in the mono face beside 복사. 에이전트 스킬 rows show each agent's 연결됨, 설치되지 않음 or problem, with the skill file's path in the row's ⓘ; the pane has no footnotes or command list. 데이터 및 정보 has a 보관 group (오래된 공지 정리 and 저장 공간, the latter showing its size with a 폴더 보기 ↗ link that reveals the data folder), then 백업 및 복원, then 정보 with the Rhythm version row linking the repository (↗). A backup preview shows only its counts and creation time; the restore caveat stays in the ⓘ and the confirmation dialog. Sizes use KB below 1 MiB, MB below 1 GiB and GB otherwise, with one decimal.

## Empty, error and loading states

The window shows one confirmation at the bottom right and announces it politely. Moving notices to 휴지통 or marking a recommendation 관심 없어요 on 오늘 adds **되돌리기** to that confirmation. A replacement confirmation or page change retires the action. Read, save and interest toggles announce their changed state without adding a visible line. The reader shows each retry result in its resource row and action errors below the controls. Seat checks and mail sync results stay beside their controls.

Every page draws these states the same way (`apps/desktop/src/states.rs`), so a state looks alike wherever it appears; each page keeps its own words.

- **Empty state:** the page's 30 px line icon in `--secondary`, a centred heading (`h2`) in the Empty title style, at most one line of body text (13 px, `--secondary`, at most 360 px wide) and at most one action, an outline button with →. A first read that fails takes the same place, with the error as its line (announced as an alert) and **다시 시도**.
- **Error line:** meta-size text in `--danger`, announced at once, with a small **다시 시도** text button beside it when the failed action can run again. 다시 시도 is the only retry label. There are no bordered error boxes; the window's banner is for errors without a page. A maintenance wait is not an error and stays a neutral status; a refused read says it runs again by itself (백업·복원 또는 업데이트가 끝나면 다시 시도합니다.), offers no 다시 시도 and does so once maintenance ends, while a refused write asks the person to try again and keeps 다시 시도.
- **Loading line:** `<무엇>을 불러오는 중입니다…` at meta size in `--secondary`, announced politely.
- **Footnote:** the Footnote style, read as a label.
- **Section heading:** the Pane heading style with its count beside it in tabular meta numerals and no unit (no 개); the heading is named `<title> <count>`.
- **Reader header:** both readers (a notice, a mail) go back through the same small ghost button, ← 목록으로 돌아가기, with an `Esc` hint after it, and set their title in the Pane title style.

## Typography and layout

The app's typeface is [Interlude](https://github.com/avanturation/interlude) 1.3.1 (user decision 2026-12-12, #637): Inter's Latin and Pretendard's Hangul, balanced for interface text. The app embeds five static faces, unmodified (`apps/desktop/assets/fonts/`, registered by `fonts.rs`), and never loads a font from the network: the text family Interlude (optical size 14) in 400, 500, 600 and 700 for all text, and Interlude Display Bold (optical size 32) for the large titles: the page title, the pane title and the reader titles. Its SIL Open Font License is retained at `assets/licenses/Interlude-OFL.txt` and bundled as an application resource. GPUI cannot pick weights from a variable font, so the app rounds the in-between weights of the tokens up: 550 → 600, 650 and 750 → 700. It does not apply letter spacing yet. Italic text (`<i>`, `<em>` in notices and mail) is drawn upright (user decision 2026-12-15, #739): Interlude has no italic faces, Pretendard's Hangul has none either, and official GPUI does not slant an upright face; the reader still marks the runs italic, so a font with italic faces would show them. Each window's root view sets the app's font features (`theme::text::features`), so all text in the app inherits them: none of the font's contextual alternates and ligatures (`calt`, `clig` off), which would draw `->` as an arrow; text shows exactly the characters it holds. Tabular numerals (`tnum`) are set only on the elements that show the counts, dates and times of the Tabular Count Rule (`theme::text::Tabular`), because Interlude's `tnum` also gives hyphens, parentheses, `+`, `:` and the space tabular widths: in prose, `GPL-3.0-or-later` would open gaps around its hyphens (user decision 2026-12-12, #637). The confirmation dialog, which gpui-component draws outside those views, sets them on its heading and message; its buttons keep the defaults.

Type sits at macOS system sizes on a 13 px base (line height 1.5). Hierarchy comes from size and weight, not colour or decoration:

- **Page title** (Interlude Display 700, 26 px, line height 1.25, −0.02em): one per view, in the page header and the setup steps (a settings page has none: its Pane title, below, is the level-1 heading).
- **Pane title** (Interlude Display 700, 20 px, line height 1.3, −0.015em): a settings pane's heading, and the title of both readers (a notice's, a mail's subject).
- **Empty title** (600, 17 px): an empty state's heading.
- **Pane heading** (650, 15 px): 나를 위한 소식, 앞으로 7일 and every section heading, with a 12 px secondary note or tabular count on the same baseline.
- **Row title** (500, 14 px, line height 1.45; 650 when unread): pick titles (one line, ellipsis).
- **Body** (400, 13 px): sidebar items, banners, buttons.
- **Meta** (400, 12 px, tabular numerals): source/date lines, chips, counts.
- **Label** (600, 11 px): weekday names and event meta (400), and the sidebar's organization sub-labels and sync line (400).
- **Footnote** (400, 11 px, line height 1.7, `--muted`): footnotes and page notes.
- **Day number** (600, 15 px, tabular numerals) in a 26 px circle.

**The Tabular Count Rule.** Every count, date and time (sidebar badges, the Today subline, sync time, day numbers, meta lines) uses tabular numerals so columns and badges don't shift. Deadline labels carrying a D-day (과제·마감 and 기회's `마감 … · D-1`) stay proportional: Interlude's `tnum` also widens the hyphen, so they neither line up nor change in place (#642).

**The No-Kicker Rule.** No eyebrows, letter-spaced kickers, header notes or taglines above or around titles. The page title stands alone; context goes in the line below it.

Layout is three panes on Today and two elsewhere. The sidebar is fixed at 232 px (200 px at 1100 px and narrower; a 60 px icon column at 800 px and narrower, with name and count tooltips on hover and keyboard focus in GPUI). Main content is padded 26 px top, 32 px sides and 40 px bottom (26 px sides at 1100 px and narrower; 22/20/32 px at 800 px and narrower). On Today a fixed week pane (`clamp(360px, 34vw, 520px)`, the `--week-pane` variable) occupies the right edge and main content reserves that width. Today's blocks are separated by 28 px. At 1100 px and narrower, the week pane joins the main column after the picks. Settings uses a 176 px pane list (150 px at 1100 px and narrower; a wrapping row above the pane at 800 px and narrower) and a pane column up to 680 px; archive lists and reader share the same surfaces. Single-column pages (the archive lists and 검색, the reader, 과제·마감, 식단, 디데이 and 열람실) grow to at most 880 px (`content-max`, Settings' pane list, gap and pane column together) and stay left-aligned, so the content's right edge stays put from page to page; 오늘, 캘린더, 메일 and Settings keep their own layouts. Native window controls and a minimum window size are retained. The reader region is keyboard-focusable, has a Korean label/visible outline and scrolls wide content with horizontal arrows. Native evidence for the reader's layout is in the GPUI rows of [the roadmap](ROADMAP.md#verification-status).

Depth is flat. Panes are separated by 1 px hairlines (`--line`) and the tonal step between `--bg`, `--sidebar` and `--pane`, not by shadows. The only shadows are small control affordances: the selected segment (`0 1px 3px #0000000a`), the switch knob (`0 1px 2px #0002`), the transient save notice (`0 4px 24px #0000000c`), the lit board tile (`0 3px 12px` of the accent at 28%) and floating popovers (`0 10px 32px` black at 14%, 45% in dark). Corners are 6 px for rows, buttons, chips and events, 8 px for pick rows and banners, 10 px for AI panels, settings groups, tiles and popovers, a full pill (13 px) for interest chips, and 2 px for swatches and event bars. Motion is native-quick and only marks a change of state (durations in `apps/desktop/src/motion/mod.rs`, all ease-out but the selection glide): views, settings panes and page swaps fade in over 140 ms, entry only, so two copies of a view never coexist; opening a notice drills the reader in 24 px from the right over 200 ms and 뒤로 brings the page back 24 px from the left; a new calendar month, a meal day or week and a turned list page (이전, 다음) enter 12 px from the side they lie on over 180 ms, and the calendar's day selection rides in with its month rather than travelling across; setup steps enter 12 px from the side the user moves towards and the save notice rises 8 px, both over 180 ms; chips inserted into a picker fade in over 160 ms (GPUI has no element scale); banners (the window's error, restore and update banners and 받은 소식's feed banner) grow in over 180 ms as they fade in and fold away over 120 ms as they fade out, so the page below moves with them rather than jumping, and a leaving banner no longer takes clicks; the save notice fades out over 120 ms when a change of page clears it; a disclosure (고급, 설치 방법, the task history, 미지원 게시판) and the calendar's add form unfold and fold their content the same way, and a disclosure's chevron turns a quarter over 160 ms; when a calendar todo opens into its edit form and back, or a model's 삭제 turns into its confirmation and back, the slot eases between the two heights (180 ms growing, 120 ms shrinking) while the new content fades in; the week pane fades in with 오늘; a check mark that turns on (a board tile's mark, a board chip's plus becoming a check, a finished setup step) grows from 60% on an underdamped spring that overshoots to about 108% and settles, the one small bounce in the app; download bars ease between status polls (400 ms) and carry a slow sheen until complete, while an indeterminate bar sweeps a segment. Travel is a paint offset, so nothing around a moving element reflows. Hover highlights ease: a row, cell, tab, tile or chip fades its hover fill or border in over 80 ms and out over 180 ms, buttons ease between their normal and hover colors the same way, and row actions revealed on hover (the trash button, Today's feedback chips over its source and date) cross-fade with the row's highlight; press and focus stay immediate. A selection background glides to the new item: the sidebar's, the settings pane list's, a segmented control's thumb, the meal day tabs' and the calendar's selected day travel on a critically damped spring (280 ms response, no overshoot) that keeps its speed when the selection changes again mid-way and follows its item through scrolling and resizing at once; the label's weight and color change at once. List rows move to their new places on the same spring when a row above them leaves or arrives or the order changes: the notice lists' rows (with their pagination; the list's feedback line grows in and folds away like a banner, and a refresh that keeps the rows on screen announces its loading status without taking room), 오늘's picks, and the chips of the board and interest pickers (an opened category's chips arrive and the rest move aside); a removed row leaves at once and an arriving one appears in place (picker chips fade in); a resize takes the new places at once. Bars (`progress.rs`) draw a 6 px rounded `--line` track with an `--accent-fill` fill and expose their label and value to assistive tech; a spinner turns only while work runs. The OS reduced-motion setting, which the app reads at startup and whenever its window becomes active, works as macOS Reduce Motion does: movement stops and fades stay. Entrances fade in place with their usual timing, banners and disclosures fade without growing or folding (the page moves once), slots take their new height at once, check marks appear at full size, chevrons point the new way at once, hover fades keep theirs, while travel, selection glides, row moves, spinners, sheens, sweeps and bar easing draw their end state; the indeterminate bar then shows a faint full track.

The sidebar is opaque `--sidebar`, not macOS vibrancy; translucency is an accepted gap.

The tokens live in `apps/desktop/src/theme.rs`, whose test checks every color against `.impeccable/design.json`; typography, radii and spacing are copied by hand. Icons are SVG path data in `icon.rs`, and gpui-component draws its own controls' Lucide icons.

## Color

One system-blue accent on neutral greys, with four calendar-style family colours for institutions. Token values are in the frontmatter (light keys, and `-dark` keys for `:root[data-theme=dark]`).

- **Neutrals.** `--bg` and `--surface` are white in light mode and graphite (`#1e1e20` / `#232326`) in dark mode. `--sidebar` is a slightly darker grey than the content. `--pane` is a barely tinted surface for the week pane and banners. `--field` backs inputs.
- **Text.** `--text` for titles and body, `--text-2` for secondary content that still needs weight (such as the brand name), `--secondary` for meta lines and notes, `--muted` for placeholders, empty days and footnotes.
- **Lines.** `--line` is the hairline for separators and pane edges. `--line-strong` is for control outlines that must read as edges (secondary buttons, the notice-date marks).
- **Accent.** `--accent` is the accent as text or icon: sidebar icons, text buttons, the unread dot, focus rings, today's weekday name, pressed chips. `--accent-fill` is the accent as a filled background behind `--accent-text`: primary buttons and today's date circle. They are the same in light mode; in dark mode the fill is deeper (`#2368d4`) so white text on it stays legible, while the text accent is lighter (`#6aa6ff`). `--soft` is the selection tint for the active sidebar row, pressed chips and text selection.
- **Family colours.** `--family-main` (main academic board), `--family-computing`, `--family-engineering` and `--family-other` (fallback). They appear only as 8 px swatches in the sidebar and pick meta lines and as 3 px event bars in the week pane. AI reference dates use a dotted `--muted` bar instead, and academic calendar events a double `--secondary` bar.
- **Danger.** `--danger` for error banners (text and border, transparent background) and destructive text, and the confirm button of a destructive confirmation (영구 삭제, 삭제, 초기화, 기록 비우기): `--danger` text on a 10% `--danger` tint, 14% on hover and press, so the text keeps 4.5:1 in every state.

**The One Accent Rule.** Blue is the only chromatic UI colour. It marks selection, focus, the unread dot, today's date and primary actions, nothing else.

**The Colour-Plus-Text Rule.** A family colour always sits next to a text label (board name or source name). Colour identifies an institution at a glance; the text carries the meaning.

**The Fill-Versus-Text Rule.** White text goes on `--accent-fill`, never on `--accent`. Use `--accent` only for text and icons on neutral backgrounds.

Contrast, computed from the token values (WCAG relative luminance), not measured on screen:

- `--text`, `--text-2` and `--secondary` exceed 4.5:1 on `--bg`, `--sidebar`, `--pane` and `--soft` in both themes (lowest: `--secondary` on `--soft`, 5.63 light, 5.52 dark).
- `--muted` exceeds 4.5:1 on `--bg`, `--sidebar` and `--pane` in both themes (lowest 4.87 light on `--sidebar`).
- `--accent` is 5.72 on `--bg` light and 5.59 dark; white on `--accent-fill` is 5.72 light and 5.25 dark.
- `--accent` on `--soft` is 4.84 light and 4.88 dark, so pressed chip text (12 px/600) stays above 4.5:1 in both themes.
- Family colours as non-text marks: dark-theme bars and swatches are 5.0:1 or more on `--pane` and `--sidebar`. Light-theme bars on `--pane` are 3.13–4.71; light-theme swatches on `--sidebar` are 2.86 (`--family-other`) and 2.88 (`--family-computing`), below 3:1. The swatch is decorative and always paired with the board name.

### Visual guardrails

- **Do** use `--accent-fill` behind white text and `--accent` for accent text and icons.
- **Do** pair every family colour with its board or source name.
- **Do** use tabular numerals for counts, dates and times.
- **Do** keep feedback chips hidden until row hover/focus, visible when pressed, and always visible at 640 px and narrower.
- **Do** give settings rows a title and one control, and put explanations in the row's ⓘ popover; on a page, in the ⓘ beside its title or section heading.
- **Do** mark a control that leaves the app with ↗ (`Name::External`: 학교 원문 열기, 메뉴표 원본 보기, a skipped notice's 원문 열기, 저장 폴더에서 보기, links in a notice body) and a move inside the app with → (`Name::Arrow`: 게시판 설정 열기, 확장 기능 설정 열기, a page's settings link, an extension row's 설정, 완료's 게시판 고르기). The arrow is drawn, not part of the accessible name. A path in running text (설정 → 확장 기능) is not a control.
- **Do** link a shown board, course or date to where it lives (#587): a board name opens 받은 소식 filtered to that board, a course name opens it filtered to that course, a date opens that day in the calendar. The name itself is the link (`Button::link()`: link role, accent text, underline, eased hover, keyboard focus) with no arrow; its accessible name is the shown text. Show it as plain text while the target is unreachable (`sidebar::link_target`: the target page's extension is off, or the board is not one the sidebar lists). A link never starts network work.
- **Don't** add eyebrows, letter-spaced kickers, header notes, taglines or stat tiles.
- **Don't** introduce a second chromatic accent beyond the family marks.
- **Don't** separate panes with shadows; use hairlines and tonal steps.
- **Don't** add description lines under settings rows, tiles or buttons; a second line is only for live state or a recovery step.

State is not communicated through color alone. Thin separators organize content without purple gradients, glowing AI ornaments or fabricated activity indicators.

### Hover previews

A link that leads elsewhere shows a small card with what it points to (#589): the calendar day panel's notice and task entries and a todo's 원문, 오늘's week-pane notice and task entries, the reader's 비슷한 공지 and 알림 기록's 열기, the reader's board link and the board link inside a notice list row, and the course link of a 과제·마감 row. List rows themselves (받은 소식 and the other notice lists, 오늘's picks) show none: they already show the title and excerpt. A link that is not shown (its board unsubscribed, its extension off) shows no card either. A notice card shows the board, the title, the publication date, the deadline when the notice has one (in the shared deadline wording), and up to three lines of the stored excerpt; a task card shows the course, the kind and title, the deadline (and late deadline), and the submission state, times in the 12/24-hour setting. Neither shows read or saved state. A board card shows the organization, the board name, its unread count (outside 휴지통, as the sidebar counts it) and its latest three notices outside 휴지통 with their publication dates, or a line saying it has none yet; a course card shows 사이버캠퍼스, the course name, its unread notice count and its next three open tasks, soonest first, each title on its own full-width line with its deadline under it as 과제·마감 words it (a task whose deadline has passed but whose late deadline has not shows 지각 제출 …까지), or 남은 과제가 없습니다. (after the page's 남은 과제 list) when none is open. List lines end in an ellipsis and keep their dates. The card is 300 px wide on `--surface` with a `--line-strong` border, the 10 px card radius and the popover shadow; it sits under the link (above it when there is no room) inside the window. It opens 500 ms after the pointer rests on the link or keyboard focus reaches it (in the active window, as the sidebar's focus tooltips), stays open while the pointer is over the card, and closes 300 ms after the pointer leaves both; Escape closes it at once, and so does moving focus away unless the pointer is on the link or the card. The title and the excerpt end in an ellipsis when clamped. It fades in over 140 ms and out over 120 ms (reduced motion keeps the fades). It is a tooltip node named with everything it shows but the excerpt (or the empty-list line), which is its description. It reads only stored data: it never opens the reader, marks a notice read or fetches anything.

## Interaction and accessibility boundaries

Theme selection applies once core has saved it (core then sends the theme event); a failed save keeps the current theme. System mode follows the OS appearance. Energy profiles select scheduled-sync cadence when the interval is automatic (`0`, the default). Scheduled archive sync is independently opt-in; explicit intervals, including 60 minutes, remain exact. Effects are short, and under the OS reduced-motion setting movement stops while fades stay (`motion/`).

The interface includes labels, icon-button names, native keyboard-operable controls, focus-visible outlines, a skip link, landmarks, ordered headings and status/alert semantics. Keyboard moves follow macOS: ⌘1…⌘9 open the first nine sidebar pages, ⌘, opens 설정, ⌘F focuses the sidebar's 검색 field (in the icon column it opens 검색 with focus in its field), and ⌘[ leaves an open notice or message; the 이동 menu lists the same pages, and Windows and Linux use Ctrl. These are implementation properties, **not full accessibility conformance**.

Native accessibility evidence is in [the roadmap](ROADMAP.md#verification-status). Theme token pairs meet 4.5:1 except `--muted` on `--soft` (4.41 light, 3.88 dark), which no element renders.

GPUI view tests assert accessibility labels, roles and focus, and the native macOS checks are the GPUI rows of the roadmap. The contrast values in [Color](#color) are computed, not measured. Not yet reviewed anywhere: spoken VoiceOver output and rotor, OS text size and zoom, increased contrast, a change of the OS reduced-motion setting, screen readers on Windows. There is no increased-contrast styling, and the sidebar is opaque rather than vibrant.

## Beat branding

`assets/branding/beat.svg` is the original vector source. Four rounded bars of different heights form a rhythm recognizable at small sizes. Generated desktop icon formats in `assets/icons/` remain committed, as does the Windows installer's welcome sidebar (`installer-sidebar.bmp`, 164 × 314, rendered from `assets/branding/installer-sidebar.svg`: the same bars on the icon's green). The redesign did not touch the source SVG or the desktop icon, which still use the earlier pre-redesign colours (`#F4F1EA` bars on `#344C43`); they are not part of the current palette and do not match the in-app accent.

In the app, the mark is a small 16 px-high set of four 3 px bars in `--accent`, next to the word "Rhythm" in the sidebar brand row. It follows the theme through the accent token. Branding can evolve without changing application boundaries. The original logo follows Rhythm's GPL-3.0-or-later license; font/dependency licenses and the rights to school content remain separate.
