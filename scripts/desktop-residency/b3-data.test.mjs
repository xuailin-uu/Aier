import test from 'node:test';
import assert from 'node:assert/strict';
import { DatabaseSync } from 'node:sqlite';
import { databaseScenario, transactionScenario } from './b3-webview.mjs';
import { initialize, databaseSnapshot, verifyExport, script, readMarker, writeMarker, original, edited, fillerRows } from './b3-data.mjs';

test('emits exact original rows after UPDATE and ROLLBACK, and after isolated import cancellation',()=>{
  const db=new DatabaseSync(':memory:');
  try {
    initialize(db);
    const snapshot=databaseSnapshot(db);
    assert.equal(snapshot.payload,fillerRows);
    assert.equal(db.prepare(readMarker).get().marker,original);
    db.exec('BEGIN');
    db.exec(writeMarker);
    assert.equal(db.prepare(readMarker).get().marker,edited);
    assert.throws(()=>databaseSnapshot(db));
    db.exec('ROLLBACK');
    db.exec('BEGIN IMMEDIATE');
    db.exec(script);
    assert.equal(db.prepare('SELECT COUNT(*) AS count FROM b3_import').get().count,24);
    db.exec('ROLLBACK');
    assert.deepEqual(databaseSnapshot(db),snapshot);
  } finally { db.close(); }
});

test('checks exact committed export and catches duplicates, missing records or the uncommitted value',()=>{
  const text='-- Aier SQLite export (UTF-8)\n' +
    'INSERT INTO "b3_record" ("id","marker") VALUES (1,'+original+');\n' +
    Array.from({length:fillerRows},(_,i)=>'INSERT INTO "b3_payload" ("id") VALUES ('+(i+1)+');\n').join('');
  assert.equal(verifyExport(text).rows,fillerRows+1);
  assert.throws(()=>verifyExport(text.replace(String(original),String(edited))));
  assert.throws(()=>verifyExport(text.replace('VALUES (1);','VALUES (2);')));
  assert.throws(()=>verifyExport(text.replace('VALUES (1);','')));
});

test('both scenarios reject unsupervised execution before touching any disk or renderer',async()=>{
  for (const operation of [databaseScenario,transactionScenario]) {
    await assert.rejects(operation({permit:'',fresh:false,r:{}}),/Requires fresh supervised/);
  }
});
