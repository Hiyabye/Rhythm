-- The Cybercampus automatic check is configured in its own pane (#742 C5).
-- An old profile followed the power mode while its interval was 0; keep the
-- same cadence as explicit minutes (Eco 60, Balanced 30, Performance 15).
-- The pause control is gone, so a profile paused before the upgrade resumes.
UPDATE proactive_settings
SET scheduler_interval_minutes = CASE
    (SELECT energy_profile FROM settings WHERE id=1)
        WHEN 'eco' THEN 60
        WHEN 'performance' THEN 15
        ELSE 30
    END
WHERE scheduler_interval_minutes=0;
UPDATE proactive_settings SET scheduler_paused=0 WHERE scheduler_paused<>0;
PRAGMA user_version=51;
