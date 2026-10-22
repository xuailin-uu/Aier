import { describe, expect, it } from "vitest";
import { filterConnectionDatabases } from "./database-filter";

const names = ["app", "archive", "mysql", "information_schema"];

describe("database navigation selection compatibility", () => {
  it("shows every returned database when the header selects all", () => {
    expect(filterConnectionDatabases({ engine: "mySql", visibleDatabases: [], databaseFilterEnabled: false }, names)).toEqual(names);
  });
  it("keeps none selected after clearing the header checkbox", () => {
    expect(filterConnectionDatabases({ engine: "mySql", visibleDatabases: [], databaseFilterEnabled: true }, names)).toEqual([]);
  });
  it("keeps an explicit partial selection in server order", () => {
    expect(filterConnectionDatabases({ engine: "mySql", visibleDatabases: ["mysql", "app", "unavailable"], databaseFilterEnabled: true }, names)).toEqual(["app", "mysql"]);
  });
  it("preserves old connections until their display scope is edited", () => {
    expect(filterConnectionDatabases({ engine: "mySql", visibleDatabases: [] }, names)).toEqual(["app", "archive"]);
    expect(filterConnectionDatabases({ engine: "mySql", visibleDatabases: ["mysql"] }, names)).toEqual(["mysql"]);
    expect(filterConnectionDatabases({ engine: "postgresql", visibleDatabases: [] }, names)).toEqual(names);
  });
});
