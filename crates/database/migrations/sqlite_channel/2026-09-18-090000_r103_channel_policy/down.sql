-- R10.3 cannot erase current evidence/config to downgrade.
CREATE TEMP TABLE _r103_downgrade_guard(value INTEGER);
CREATE TEMP TRIGGER _r103_refuse_downgrade BEFORE INSERT ON _r103_downgrade_guard
BEGIN SELECT RAISE(ABORT, 'R10.3 cannot be downgraded'); END;
INSERT INTO _r103_downgrade_guard VALUES (1);
