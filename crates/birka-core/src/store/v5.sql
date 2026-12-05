CREATE INDEX session_signatures ON events(actor, seq DESC)
    WHERE actor_prefix_len IS NOT NULL;

-- Fill only the new lookup column. The payloads and the Store sequence stay intact.
ALTER TABLE events ADD COLUMN assigned_actor TEXT;
DROP TRIGGER events_no_update;
UPDATE events SET assigned_actor = birka_event_assignee(payload, actor)
WHERE birka_event_assignee(payload, actor) IS NOT NULL;
CREATE TRIGGER events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;

CREATE INDEX event_assignments ON events(project_id, assigned_actor)
    WHERE assigned_actor IS NOT NULL;
