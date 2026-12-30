# Cybercampus fixtures

Synthetic pages that keep the element structure, class names, scripts and date
formats of eClass (`eclass.sogang.ac.kr`) pages observed on 2026-11-06 with a
Korean `Accept-Language`; the assignment list's empty-state line and the TODO
list's style rules were checked again on 2026-12-07. A real empty assignment
list or empty TODO answer has not been observed: `activity_empty.html` and
`todo_empty.html` are those pages' observed templates without rows. Course
names, keys, people, numbers and text are invented; no page of a real account
is committed.

| File | Route |
| --- | --- |
| `terms.html` | `GET /ilos/main/rg/regular_register_list_form.acl` (excerpt of its script) |
| `main_form.html` | `GET /ilos/main/main_form.acl` (excerpt of the home page's TA course anchors, from eclass-cli `assistant_test.go`'s observed shape) |
| `courses.html` | `POST /ilos/main/rg/regular_register_list.acl` |
| `notice_list.html` | `POST /ilos/cls/st/notice/notice_list.acl` |
| `notice_view.html` | `POST /ilos/cls/st/notice/notice_view_pop.acl` |
| `assistant_notice_list.html` | `POST /ilos/cls/pf/notice/notice_list.acl` (same shape; 8 per page) |
| `assistant_notice_view.html` | `POST /ilos/cls/pf/notice/notice_view_pop.acl` (the student view shape with the PF attachment route) |
| `assistant_efile_list.html` | `POST /ilos/cls/pf/co/efile_list.acl` (the student fragment's shape for the TA notice's file) |
| `efile_list.html` | `POST /ilos/cls/st/co/efile_list.acl` (shape from rycont/eclass-cli tests) |
| `activity.html` | `POST /ilos/cls/st/activity/activity_list.acl` with `type=report` |
| `activity_empty.html` | The same route for a course without assignments (other activities only) |
| `report_submitted.html`, `report_open.html` | `GET /ilos/cls/st/report/report_view_form.acl?RT_SEQ=` |
| `todo.html` | `POST /ilos/mp/todo_list.acl` |
| `todo_empty.html` | The same route with no TODO item |
