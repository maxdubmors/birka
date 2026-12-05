CREATE TABLE actor_display_names (
    actor TEXT PRIMARY KEY NOT NULL,
    display_name TEXT NOT NULL,
    source TEXT NOT NULL
);

-- Session prefixes are looked up Store-wide by Actor (actor::session_prefix).
CREATE INDEX session_signatures ON events(actor, seq DESC)
    WHERE actor_prefix_len IS NOT NULL;
