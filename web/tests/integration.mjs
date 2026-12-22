// Real CLI -> loopback server -> production SPA with empty local model storage.
import { chromium } from 'playwright-core'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, writeFile, mkdir, truncate, stat, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { resolve, join } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import assert from 'node:assert/strict'
import { pdf, epub } from './fixtures.mjs'

const root = resolve(import.meta.dirname, '../..')
const tmp = await mkdtemp(join(tmpdir(), 'cadence-loopback-'))
const env = { HOME: tmp, PATH: process.env.PATH, CADENCE_LOCAL: '1', CADENCE_LOCAL_PORT: '0',
  CADENCE_DATA: join(tmp, 'data'), CADENCE_MODELS_DIR: join(tmp, 'models'), CADENCE_STATE_DIR: join(tmp, 'state') }
const bin = name => join(root, 'target/release', name)
let browser, server, origin, logs = ''
const timed = async (fn, what) => {
  for (let n=0;n<120;n++){
    const value = await fn()
    if (value) return value
    await delay(100)
  }
  throw Error('Timed out waiting for '+what)
}
async function start(){
  logs = ''
  server = spawn(bin('cadence-server'),[],{env,cwd:root,stdio:['ignore','ignore','pipe']})
  server.stderr.on('data', chunk => {logs+=chunk})
  await once(server,'spawn')
  const match = await timed(()=>{
    assert.equal(server.exitCode,null,logs)
    return logs.match(/Cadence on (127\.0\.0\.1:\d+),/)
  },'server listener')
  origin = 'http://'+match[1]
}
async function stop(){
  if(server && server.exitCode===null && !server.signalCode){
    const closed = once(server, 'exit')
    server.kill()
    await closed
  }
}
function cli(args, code=0){
  const result = spawnSync(bin('cadence'),args,{env,cwd:root,input:origin+'\n',encoding:'utf8',timeout:45000})
  assert.equal(result.status,code,result.stderr+' '+String(result.error??''))
  return result.stdout.trim()
}
const endpoint = path => origin+'/api/v1/'+path
async function api(path,init){
  const r = await fetch(endpoint(path),init)
  assert.ok(r.ok,path+' returned '+r.status)
  return r.json()
}
const waitStatus = (id,status)=>timed(async()=>{
  const book = await api('books/'+id)
  return book.status===status && book
},status)
const button = (page,name)=>page.getByRole('button',{name,exact:true})
async function finish(failed){
  const id=failed.id
  // Seed synthetic audio checkpoints after the missing-model failure. Retry reuses them without inference.
  const scratch = join(tmp,'data/books',id,'scratch/kokoro-v1/quantized/am_michael')
  await mkdir(scratch,{recursive:true})
  const tones = Buffer.alloc(48000)
  for(let i=0;i<24000;i++)tones.writeInt16LE(Math.round(1800*Math.sin(i*0.12)),i*2)
  for(let i=0;i<failed.sentence_count;i++)await writeFile(join(scratch,i+'.pcm'),tones)
  cli(['retry',id])
  const ready = await waitStatus(id,'READY')
  assert.equal(ready.duration_ms,failed.sentence_count*1000)
  return ready
}
const shots = process.env.CADENCE_SCREENSHOTS
try {
  await mkdir(env.CADENCE_MODELS_DIR,{recursive:true})
  await start()
  cli(['login'])
  assert.equal((await stat(join(tmp,'.config/cadence/config.toml'))).mode & 0o777,0o600)
  const health = await api('health')
  assert.equal(health.processing.location,'server')
  assert.equal(health.processing.kokoro_ready,false)
  const sample = join(tmp,'Garden.md')
  await writeFile(sample,'# The garden\n\nThe gate was open. A robin took flight.\n\n## Dusk\n\nThe lamps were lit.')
  const id = cli(['push',sample,'--where','server','--title','The Garden','--author','A. Reed','--watch'],1).split('\n')[0]
  assert.match(id,/^[a-f0-9]{32}$/)
  const failed = await waitStatus(id,'FAILED')
  assert.match(failed.error,/cadence models install|missing/i)
  assert.equal(failed.provider,'kokoro')
  assert.equal(failed.readable,true)
  assert.match(cli(['status',id]),/FAILED.*kokoro/)
  const ready = await finish(failed)
  assert.match(cli(['ls']),/READY/)
  const media = endpoint('books/'+id+'/audio')
  const head = await fetch(media,{headers:{'Accept-Encoding':'gzip'}})
  assert.equal(head.headers.get('content-encoding'),null)
  const bytes = Buffer.from(await head.arrayBuffer())
  assert.equal(bytes.length,ready.audio_size_bytes)
  assert.equal(bytes.toString('ascii',4,8),'ftyp')
  const parts=[]
  for(const range of ['bytes=0-1023','bytes=1024-']){
    const part=await fetch(media,{headers:{Range:range,'If-Range':head.headers.get('etag'),'Accept-Encoding':'gzip'}})
    assert.equal(part.status,206)
    assert.equal(part.headers.get('content-encoding'),null)
    parts.push(Buffer.from(await part.arrayBuffer()))
  }
  assert.deepEqual(Buffer.concat(parts),bytes)
  const timeline = await api('books/'+id+'/timeline')
  assert.ok(timeline.sentences.every(s=>s.text===''&&!s.anchor))

  // A sparse 50 MB+ file forces the native CLI down the six-part path.
  const large = join(tmp,'large.txt')
  await writeFile(large,'x')
  await truncate(large,50000001)
  const largeID = cli(['push',large,'--where','server'])
  const rejected = await waitStatus(largeID,'FAILED')
  assert.match(rejected.error,/text file too large/)
  assert.equal(rejected.source_size_bytes,50000001)
  cli(['rm',largeID])
  const waiting=[]
  for (const [name,contents] of [['Harbor.pdf',pdf(['The harbor was calm.','A light came on.'])],['Lantern.epub',epub]]){
    const path=join(tmp,name)
    await writeFile(path,contents)
    const other=cli(['push',path,'--where','server','--author',name.startsWith('Harbor')?'M. Field':'T. Lane'])
    const readable=await waitStatus(other,'FAILED')
    assert.equal(readable.readable,true)
    waiting.push(readable)
  }

  browser = await chromium.launch({executablePath:process.env.CHROMIUM||'/usr/bin/chromium'})
  const ctx = await browser.newContext()
  const page = await ctx.newPage()
  page.setDefaultTimeout(10000)
  const errors=[]
  page.on('pageerror',e=>errors.push(e.message))
  page.on('console',m=>{if(m.type()==='error'&&!/404|net::ERR_(INTERNET_DISCONNECTED|FAILED)|Permissions policy violation: unload/.test(m.text())) errors.push(m.text().slice(0,300))})
  await page.goto(origin)
  await page.waitForFunction(async()=>!!(await navigator.serviceWorker.getRegistration())?.active)
  const card=title=>page.locator('.card').filter({hasText:title})
  await card('The Garden').waitFor()
  await card('Harbor').click()
  await page.waitForFunction(()=>document.querySelector('canvas')?.width>300)
  await button(page,'‹ Library').click()
  await card('Lantern Notes').click()
  await page.frameLocator('iframe').first().getByText('The lamp was lit.',{exact:false}).waitFor()
  await button(page,'‹ Library').click()
  // Finish both early-readable books and confirm the real library refreshes.
  for(const book of waiting)await finish(book)
  await page.getByText('Audio failed · Readable').first().waitFor({state:'detached'})
  if(shots){
    await page.setViewportSize({width:860,height:720})
    await page.screenshot({path:join(shots,'library.png')})
  }
  // Real extraction: a sentence split by <em> in the second EPUB section survives listening -> reading -> listening.
  await card('Lantern Notes').click()
  await button(page,'Contents').click()
  await page.locator('.entry',{hasText:'Tides'}).click()
  await page.locator('.transcript span',{hasText:'The boats rose.'}).click()
  await button(page,'Reading').click()
  await page.frameLocator('iframe').first().getByText('boats',{exact:false}).waitFor()
  await button(page,'Listening').click()
  assert.equal(await page.locator('.spoken').innerText(),'The boats rose.')
  await button(page,'‹ Library').click()
  await card('The Garden').click()
  await page.locator('#line2').click()
  await button(page,'Bookmark').click()
  await button(page,'Reading').click()
  await page.locator('#s2').waitFor()
  if(shots)await page.screenshot({path:join(shots,'reading.png')})
  await button(page,'Listening').click()
  assert.equal(await page.locator('.spoken').innerText(),'A robin took flight.')
  await page.locator('button.play').click()
  await page.waitForFunction(()=>document.querySelector('audio').currentTime>2.1)
  await page.locator('button.play').click()
  if(shots)await page.screenshot({path:join(shots,'listener.png')})
  await button(page,'‹ Library').click()
  await timed(async()=> (await api('books/'+id)).bookmarks.length===1,'synced bookmark')
  await button(page,'Manage The Garden').click()
  await button(page,'Save offline').click()
  await page.locator('form').waitFor({state:'detached'})
  const cachedAssets = () => page.evaluate(async id => {
    const key='cadence-'+id
    if(!(await caches.has(key)))return []
    return (await (await caches.open(key)).keys()).map(r=>new URL(r.url).pathname.split('/').at(-1)).sort()
  },id)
  assert.deepEqual(await cachedAssets(),['audio','manifest','rendered','source'])
  await ctx.setOffline(true)
  await page.reload()
  await card('The Garden').click()
  await button(page,'Reading').click()
  await page.locator('#s1').click()
  await button(page,'Listening').click()
  await page.waitForFunction(()=>document.querySelector('audio').currentSrc.startsWith('blob:'))
  await page.locator('button.play').click()
  await page.waitForFunction(()=>document.querySelector('audio').currentTime>1.15)
  await page.locator('button.play').click()
  assert.equal(await page.locator('.spoken').innerText(),'The gate was open.')
  await button(page,'‹ Library').click()
  await ctx.setOffline(false)
  await page.evaluate(()=>window.dispatchEvent(new Event('online')))
  await timed(async()=> (await api('books/'+id)).progress?.sentence_id===1,'replayed offline position')
  await button(page,'Manage The Garden').click()
  await button(page,'Remove download').click()
  await page.locator('form').waitFor({state:'detached'})
  assert.deepEqual(await cachedAssets(),[])
  assert.deepEqual(errors,[])
  await stop()
  await start()
  const restored=await api('books/'+id)
  assert.equal(restored.bookmarks.length,1)
  assert.equal(restored.progress.sentence_id,1)
  console.log('Passed real CLI, SSE, 50 MB+ upload, retry, M4A ranges, three reader formats, sync, offline reload and restart')
} finally {
  await browser?.close()
  await stop()
  await rm(tmp,{recursive:true,force:true})
}
