import { describe, expect, it } from "vitest";
import { objectSql, quoteObject } from "./object-sql";
import type { ObjectTarget } from "./ObjectBrowser";
const target: ObjectTarget = { connectionId: "fixture", database: "db", schema: null, kind: "views", name: "a`; DROP TABLE users; --", details: [] };
describe("database object SQL targeting", () => {
  it("quotes MySQL names as one identifier", () => {
    expect(objectSql("mySql", target, true)).toBe("DROP VIEW `db`.`a``; DROP TABLE users; --`;");
  });
  it("quotes PostgreSQL schemas and SQLite identifiers", () => {
    expect(quoteObject("postgresql", 'a"b')).toBe('"a""b"');
    expect(objectSql("sqlite", { ...target, name: 'a"b' }, true)).toBe('DROP VIEW "a""b";');
  });
  it("deletes the exact PostgreSQL overload and rejects missing signatures", () => {
    const overloaded = { ...target, kind: "functions" as const, name: "f(integer)", details: ["definition", '"custom"."f"(integer)'] };
    expect(objectSql("postgresql", overloaded, true)).toBe('DROP FUNCTION "custom"."f"(integer);');
    expect(() => objectSql("postgresql", { ...overloaded, details: [] }, true)).toThrow("参数签名");
  });
  it.each(["mySql", "postgresql", "sqlite"] as const)("creates an index on the chosen table with %s identifier rules", (engine) => {
    const sql = objectSql(engine, { ...target, kind: "indexes", name: "by_name", schema: engine === "postgresql" ? "public" : null, details: ["", 'people"records'] });
    expect(sql).toBe(engine === "mySql" ? 'CREATE INDEX `by_name`\nON `db`.`people"records` (`column_name`);' : engine === "postgresql" ? 'CREATE INDEX "by_name"\nON "public"."people""records" ("column_name");' : 'CREATE INDEX "by_name"\nON "people""records" ("column_name");');
  });

});
