// Build a real transient Cadence library for XCTest using synthetic media and empty model storage.
import assert from 'node:assert/strict'
import {spawn, spawnSync} from 'node:child_process'
import {mkdir, mkdtemp, rm, writeFile} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join, resolve} from 'node:path'
import {setTimeout as delay} from 'node:timers/promises'
import {randomUUID} from 'node:crypto'
import {pdf, epub} from '../web/tests/fixtures.mjs'

const root = resolve(import.meta.dirname, '..')
const check = process.argv.includes('--check')
const home = await mkdtemp(join(tmpdir(), 'cadence-simulator-'))
const env = {HOME:home, PATH:process.env.PATH, CADENCE_LOCAL:'1', CADENCE_DATA:join(home,'data'),
  CADENCE_LOCAL_PORT: check ? '0' : '38129', CADENCE_MODELS_DIR:join(home,'models')}
await mkdir(env.CADENCE_MODELS_DIR,{recursive:true})
const bin = name => join(root,'target/release',name)
const server = spawn(bin('cadence-server'),[],{cwd:root,env,stdio:['ignore','ignore','pipe']})
let log = '', origin, stopped = false
server.stderr.on('data',d=>{ log=(log+d).slice(-4096) })
server.on('error',err=>{log=String(err);stopped=true})
const exited = new Promise(resolve=>server.once('close',resolve))
for (const signal of ['SIGINT','SIGTERM','SIGHUP']) process.on(signal,()=>{
  stopped = true
  server.kill()
})
async function waitFor(what,fn) {
  for (let i=0;i<300;i++) {
    if (stopped || server.exitCode!==null) throw Error('Server stopped. '+log)
    const result = await fn()
    if (result) return result
    await delay(100)
  }
  throw Error('Timed out waiting for '+what)
}
function run(tool,args) {
  const result=spawnSync(tool,args,{env,cwd:home,encoding:'utf8',input:origin+'\n',timeout:45000})
  assert.equal(result.status,0,result.stderr || String(result.error))
  return result.stdout.trim()
}
const cli = (...args)=>run(bin('cadence'),args)
async function get(path,options) {
  const response=await fetch(origin+'/api/v1/'+path,options)
  assert.ok(response.ok,path+' returned '+response.status)
  return response.json()
}
function status(id,want) {
  return waitFor(want,async()=>{
    const book=await get('books/'+id)
    return book.status===want && book
  })
}
const chapters = [
  '# Departure','The path starts by the water. We head east before sunrise.',
  'A stone bridge crosses the channel. Footsteps echo under the arch.',
  'The sky turns pale. A bell rings in the distance. The harbor comes into view.',
  '# Return','The boats rose. A gull followed the ferry.',
  'The path turned inland. We followed it home. The walk was over.'
]
const samples = [
  ['Morning Walk','md',chapters.join('\n\n')],
  ['Lantern Notes','epub',epub],
  ['Field Report','pdf',pdf(['A survey of the north shore.','The tide pool was full.','The water receded.'])],
  ['Trail Notes','txt','The train arrived. The trail opened. We walked to the lookout. The clouds lifted. We turned back.']
]
async function seed([title,format,data]) {
  const source=join(home,'book.'+format)
  await writeFile(source,data)
  const audio=join(home,'trail.mp3')
  const companion=format==='txt'
  if (companion) run('ffmpeg',['-loglevel','error','-f','lavfi','-i','sine=frequency=328:duration=90','-af','volume=0.04',audio])
  const id=cli('push',source,'--where','server','--title',title,'--author','Test Library',...(companion?['--audio',audio]:[]))
  assert.match(id,/^[a-f0-9]{32}$/)
  const failed=await status(id,'FAILED')
  assert.match(failed.error,/cadence models install|missing|whisper/i)
  const scratch=join(env.CADENCE_DATA,'books',id,'scratch')
  const path='books/'+id+'/'
  const {sentences}=await get(path+'manifest')
  if (companion) {
    // A recorded introduction precedes the matching words.
    const words=[{word:'Welcome',start:0},{word:'back',start:1}]
    for (const s of sentences) s.text.split(' ').forEach((word,n)=>words.push({word,start:3+s.id*16+n/2}))
    const dir=join(scratch,'whisper','small.en')
    await mkdir(dir,{recursive:true})
    await writeFile(join(dir,'0.json'),JSON.stringify({words}))
  } else {
    // Silent lead and a quiet tone at each start, with long enough clips to pause inside one.
    const dir=join(scratch,'kokoro-v1','quantized','am_michael')
    await mkdir(dir,{recursive:true})
    const seconds=Math.max(5,Math.ceil(90/sentences.length))
    for (const s of sentences) {
      const pcm=Buffer.alloc(seconds*48000)
      for (let i=0;i<24000*seconds;i++) {
        const wave=Math.sin(2*Math.PI*i*(240+s.id*25)/24000)
        pcm.writeInt16LE(Math.round((i%24000<1200?1000:25)*wave),2*i)
      }
      await writeFile(join(dir,s.id+'.pcm'),pcm)
    }
  }
  cli('retry',id)
  const ready=await status(id,'READY')
  assert.ok(ready.duration_ms>=89000)
  if (title==='Morning Walk') assert.equal(ready.duration_ms,98000)
  const full=await get(path+'manifest'), watch=await get(path+'timeline')
  if (format==='md') {
    assert.deepEqual(full.chapters.map(c=>c.title),['Departure','Return'])
    assert.ok(full.sentences.some(s=>s.chapter_index===1 && s.text==='The boats rose.'))
  }
  assert.ok(watch.sentences.every(s=>!s.text&&!s.anchor))
  assert.deepEqual(full.sentences.map(s=>s.start_ms),watch.sentences.map(s=>s.start_ms))
  for (const item of ['audio','source',...(['md','txt'].includes(format)?['rendered']:[])]) {
    const r=await fetch(origin+'/api/v1/'+path+item,{headers:{Range:'bytes=0-7'}})
    assert.equal(r.status,206)
    assert.equal((await r.arrayBuffer()).byteLength,8)
  }
  console.log('Ready',title,format,ready.duration_ms+'ms')
  return full
}
async function walk(book) {
  const post=(device,events=[])=>get('sync',{method:'POST',headers:{'Content-Type':'application/json','X-Device-Name':device},
    body:JSON.stringify({since_seq:0,events})})
  const save=(n,ms)=>({event_id:randomUUID(),kind:'progress',device_name:'watch',last_mode:'listening',book_id:book.book_id,
    chapter_index:0,sentence_id:n,audio_offset_ms:book.sentences[n].start_ms+ms,client_seq:n,updated_at:new Date().toISOString()})
  const old=save(1,1200),pause=save(4,2750)
  // Cellular sends the final position. The ad-hoc phone relay repeats it and delivers a stale event late.
  for(const [device,e] of [['watch',pause],['iphone',pause],['iphone',old]]) {
    assert.deepEqual((await post(device,[e])).acked,[e.event_id])
  }
  assert.equal((await get('books/'+book.book_id)).progress.event_id,pause.event_id)
  assert.ok((await post('iphone')).changes.some(e=>e.event_id===pause.event_id))
  console.log('Watch pause survived duplicate and out-of-order phone delivery')
}
try {
  origin='http://'+await waitFor('loopback listener',()=>log.match(/Cadence on (127\.0\.0\.1:\d+),/)?.[1])
  cli('login')
  assert.equal((await get('health')).processing.kokoro_ready,false)
  const books=[]
  for(const sample of samples) books.push(await seed(sample))
  assert.equal((await get('books')).length,samples.length)
  if (check) await walk(books[0])
  else {
    console.log('Simulator fixtures available at '+origin+'. Stop with Ctrl-C.')
    await exited
    if (!stopped) throw Error('Unexpected server exit. '+log)
  }
} finally {
  if (server.exitCode===null&&!server.signalCode) server.kill()
  await exited
  await rm(home,{recursive:true,force:true})
}
