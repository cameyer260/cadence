import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import { active, offset } from '../../web/src/model.ts'

const dir = process.argv[2]
const files = readdirSync(dir)
assert.equal(files.length, 8)
for (const file of files) {
  const { book, reader, expected } = JSON.parse(readFileSync(join(dir, file)))
  const lines = reader.sentences
  assert.equal(book.id, reader.book_id)
  assert.equal(book.duration_ms, reader.duration_ms)
  for (const [id, start] of expected.entries()) {
    // A reader can create a bookmark before synthesis supplies any timings.
    const bookmark = audio_offset_ms => ({ sentence_id: id, audio_offset_ms })
    assert.equal(offset(lines, bookmark(0)), start)
    const end = expected[id+1] ?? book.duration_ms
    for (const ms of [start, Math.floor((start + end) / 2), end - 1]) {
      assert.equal(active(lines, ms), id, file + ' at ' + ms)
      assert.equal(offset(lines, bookmark(ms)), ms)
    }
  }
}
console.log('Web timeline lookups passed for all eight generated books')
