#!/bin/sh
# Exercise a local image in an isolated network with throwaway storage and no model weights.
set -eu
cd "$(dirname "$0")/.."
engine=${CONTAINER_ENGINE:-podman}
image=${CADENCE_IMAGE:-localhost/cadence:local-check}
node=docker.io/library/node:24-bookworm-slim
cid=
cleanup() {
  if [ -n "$cid" ]; then
    "$engine" rm -f "$cid" >/dev/null
    cid=
  fi
}
trap cleanup EXIT
"$engine" build -t "$image" -f deploy/Dockerfile .
# The Node image used by the web stage doubles as a local HTTP client.
for local_mode in 1 0; do
  cid=$("$engine" run -d --init --network none --read-only --cap-drop ALL --security-opt no-new-privileges \
    --user 1000:1000 --tmpfs /tmp:size=256m --tmpfs /var/lib/cadence:mode=1777 \
    -e CADENCE_MODELS_DIR=/var/lib/cadence/models \
    -e CADENCE_LOCAL="$local_mode" -e CADENCE_BIND=127.0.0.1:3100 -e CF_TEAM=fixture -e CF_AUD=fixture "$image")
  "$engine" run --rm -i --network "container:$cid" -v "$PWD/web/tests/fixtures.mjs:/fixtures.mjs:ro" "$node" node --input-type=module - "$local_mode" <<'JS'
import assert from 'node:assert/strict'
import {pdf} from '/fixtures.mjs'
import {setTimeout as sleep} from 'node:timers/promises'
const origin='http://127.0.0.1:3100'
const api=path=>origin+'/api/v1/'+path
const health=await fetch(api('health'))
const home=await fetch(origin)
if(process.argv[2]==='0'){
  assert.equal(health.status,401)
  assert.equal(home.status,401)
  console.log('Image rejected unsigned API and web requests')
}else{
  assert.equal(home.status,200)
  const html=await home.text()
  const script=html.match(/src="(\/assets\/[^"]+\.js)"/)[1]
  assert.equal((await fetch(origin+script)).status,200)
  const status=await health.json()
  assert.equal(status.database,'ok')
  assert.equal(status.processing.location,'server')
  assert.equal(status.processing.kokoro_ready,false)
  assert.equal(status.processing.whisper_cli_ready,true)
  assert.equal(Object.hasOwn(status,'tts'),false)
  for (const [name,data] of [
    ['rain.md','# Rain\n\nIt rained.'],
    ['shore.pdf',pdf(['The harbor was calm.','The water rose.','The tide receded.'],[['The harbor',1],['Low tide',3]])]
  ]) {
    const body=new FormData()
    body.set('book',new Blob([data]),name)
    const response=await fetch(api('books'),{method:'POST',headers:{'X-Device-Name':'test'},body})
    assert.equal(response.status,202)
    const {book_id}=await response.json()
    let book
    for(let n=0;n<60;n++){
      book=await (await fetch(api('books/'+book_id))).json()
      if(book.status==='FAILED') break
      await sleep(100)
    }
    assert.equal(book.readable,true)
    assert.equal(book.provider,'kokoro')
    assert.match(book.error,/cadence models install|missing/i)
    if (name.endsWith('.pdf')) {
      assert.deepEqual(book.chapters.map(c=>[c.title,c.sentence_start]),[['The harbor',0],['Low tide',2]])
    }
  }
  console.log('Image served the web app, extracted Markdown and PDF outlines and stopped at the missing local models')
}
JS
  if [ "$local_mode" = 1 ]; then
    "$engine" exec -i "$cid" env CADENCE_BACKUP_ROOT=/var/lib/cadence sh -s < deploy/backup-db.sh
    "$engine" exec "$cid" sh -ec 'for tool in cadence whisper-cli ffmpeg ffprobe pdftotext pdftohtml pdftoppm unzip sqlite3; do command -v "$tool"; done'
  fi
  cleanup
done
