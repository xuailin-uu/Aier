import type { DatabaseEngine } from "../../lib/ipc/bindings";

export const databaseEngines: Record<DatabaseEngine, { label: string; icon: string }> = {
  mySql: { label: "MySQL", icon: "/database-icons/mysql.svg" },
  postgresql: { label: "PostgreSQL", icon: "/database-icons/postgresql.svg" },
  sqlite: { label: "SQLite", icon: "/database-icons/sqlite.svg" },
  mongoDb: { label: "MongoDB", icon: "/database-icons/mongodb.svg" },
  redis: { label: "Redis", icon: "/database-icons/redis.svg" },
};
