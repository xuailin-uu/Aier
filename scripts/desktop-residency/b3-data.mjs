// Fixture data is synthetic. No production SQL, credentials or model services.
export const original = 721407;
export const edited = 861924;
export const fillerRows = 32768;
export const readMarker = 'SELECT marker FROM b3_record WHERE id = 1;';
export const writeMarker = 'UPDATE b3_record SET marker = ' + edited + ' WHERE id = 1;';
export const script = Array.from({length:24}, (_,i) =>
  'INSERT INTO b3_import (id) VALUES (' + (i + 1) + ');\n').join('');

export function initialize(db) {
  db.exec('PRAGMA journal_mode = WAL;');
  db.exec('BEGIN IMMEDIATE;');
  try {
    db.exec('CREATE TABLE b3_record (id INTEGER PRIMARY KEY, marker INTEGER NOT NULL);');
    db.exec('CREATE TABLE b3_import (id INTEGER PRIMARY KEY);');
    db.exec('CREATE TABLE b3_payload (id INTEGER PRIMARY KEY);');
    db.prepare('INSERT INTO b3_record VALUES (1, ?)').run(original);
    db.prepare('WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < ?) INSERT INTO b3_payload SELECT n FROM seq').run(fillerRows);
    db.exec('COMMIT;');
  } catch (error) {
    db.exec('ROLLBACK;');
    throw error;
  }
}

export function databaseSnapshot(db) {
  const {marker, imported, payload} = db.prepare(
    'SELECT marker, (SELECT COUNT(*) FROM b3_import) AS imported, (SELECT COUNT(*) FROM b3_payload) AS payload FROM b3_record WHERE id = 1'
  ).get();
  if (marker !== original || imported !== 0 || payload !== fillerRows) {
    throw Error('SQLite unexpectedly changed outside the original transaction');
  }
  return {original:true, imported, payload};
}

export function verifyExport(text) {
  // Only inspect specific expected statements. Never execute exported SQL.
  const record = text.match(/^INSERT INTO "b3_record" .+$/gm) ?? [];
  const expected = 'INSERT INTO "b3_record" ("id","marker") VALUES (1,' + original + ');';
  const rows = [...text.matchAll(/^INSERT INTO "b3_payload" \("id"\) VALUES \((\d+)\);$/gm)];
  const ids = new Set(rows.map(match => Number(match[1])));
  if (record.length !== 1 || record[0] !== expected || text.includes(String(edited)) ||
      rows.length !== fillerRows || ids.size !== fillerRows ||
      rows.some(match => Number(match[1]) < 1 || Number(match[1]) > fillerRows) ||
      text.includes('INSERT INTO "b3_import"') || !text.startsWith('-- Aier SQLite export (UTF-8)')) {
    throw Error('SQLite export lacked the exact committed snapshot');
  }
  return {original:true, dirty:false, rows:rows.length+1, bytes:Buffer.byteLength(text)};
}
