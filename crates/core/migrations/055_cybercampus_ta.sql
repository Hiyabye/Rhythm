-- 조교(TA) courses from eClass's main page. Existing courses are student
-- courses; the sidebar setting starts off on every profile.
ALTER TABLE cybercampus_courses ADD COLUMN assistant INTEGER NOT NULL DEFAULT 0 CHECK(assistant IN (0,1));
ALTER TABLE settings ADD COLUMN cybercampus_ta INTEGER NOT NULL DEFAULT 0 CHECK(cybercampus_ta IN (0,1));
PRAGMA user_version=55;
