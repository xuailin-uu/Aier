export const developerEntryKey = "developer-toolbox.developer-entry.v1";

export function readDeveloperEntry(): "locked" | "unlocked" {
  try {
    return localStorage.getItem(developerEntryKey) === "unlocked" ? "unlocked" : "locked";
  } catch {
    return "locked";
  }
}
