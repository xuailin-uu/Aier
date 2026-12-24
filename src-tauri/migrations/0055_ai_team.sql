CREATE TABLE ai_team_state (
  id INTEGER PRIMARY KEY CHECK(id = 1),
  revision INTEGER NOT NULL,
  payload BLOB NOT NULL
);
