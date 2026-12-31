// Run against a local Vite dev server: npm run dev -- --host 127.0.0.1 --port 5173 --strictPort
// Every API response is mocked with synthetic books, so the browser never contacts a real library.
import {chromium} from 'playwright-core'
import assert from 'node:assert/strict'
import {pdf,epub,book as epubBook,wav} from './fixtures.mjs'

const base=process.env.BASE_URL||'http://127.0.0.1:5173/'
const browser=await chromium.launch({executablePath:process.env.CHROMIUM||'/usr/bin/chromium',args:['--autoplay-policy=no-user-gesture-required']})

const id=n=>String(n).repeat(32)
const book=(n,o)=>({id:id(n),author:'Synthetic Author',readable:true,status:'READY',stage:'Ready',progress_pct:100,updated_at:'2026-12-11T10:00:00.000Z',duration_ms:10000,audio_size_bytes:160044,...o})
const story=book(1,{title:'A Quiet Room',format:'md',requested_provider:'auto',provider:'deepinfra-kokoro',provider_reason:'Google allowance exhausted'})
const other=book(2,{title:'Second Shelf',format:'txt',audio_source:'tts:kokoro',provider:'kokoro',voice:'am_michael'})
const paper=book(3,{title:'Two Page Report',format:'pdf',audio_source:'human'})
const lantern=book(4,{title:'Lantern Notes',format:'epub',status:'PROCESSING',stage:'Narrating',progress_pct:40,duration_ms:0})
// Longer books for listening -> reading -> listening round trips away from the first sentence and page.
const walk=book(5,{title:'Long Walk',format:'md',duration_ms:80000})
const field=book(6,{title:'Field Report',format:'pdf',duration_ms:9000})
const tides=book(7,{title:'Tide Tables',format:'epub',duration_ms:54000})
// A ten-minute recording (9.6 MB of WAV) for measuring what Listening transfers.
const train=book(8,{title:'Night Train',format:'md',duration_ms:600000})
const books=[story,other,paper,lantern,walk,field,tides,train]
const gates=['north','river','stone','cedar','orchard','harbor','mill','chapel']
const steps=Array.from({length:80},(_,i)=>`Walker step ${i} passes the ${gates[i%8]} gate and keeps a steady pace beside the long low wall.`)
// Evening has a quote split by inline markup (10), a repeated sentence (4 and 14), a noteref (12) and a line break (16).
const morning=Array.from({length:6},(_,i)=>`Morning note ${i} records a calm sea.`)
const evening=Array.from({length:48},(_,i)=>`Evening line ${i} follows the water as it climbs the harbor steps and settles against the painted posts again.`)
const bell='The bell rang over the harbor and the gulls lifted from the painted posts at once.'
evening[4]=evening[14]=bell
const eveningHtml=evening.map((t,i)=>i===10?t.replace('water as it','<em>water as</em> it'):
  i===12?t.replace('water as','water<a epub:type="noteref" href="#n1">1</a> as'):i===16?t.replace('water as','water<br/>as'):t)
const tideLines=[...morning,...evening]
const tideChapters=[['Morning',morning],['Evening',eveningHtml]]
const tideAnchors=[]
for(const [chapter,paras] of [[1,morning],[2,evening]]){
  const all=paras.join(' ')
  let cursor=0
  for(const text of paras){
    const at=all.indexOf(text,cursor)
    cursor=at+text.length
    tideAnchors.push({epub:{href:`OEBPS/c${chapter}.xhtml`,progression:at/all.length,quote:{exact:text,prefix:all.slice(Math.max(0,at-24),at),suffix:all.slice(cursor,cursor+24)}}})
  }
}
const tideBook=epubBook('Tide Tables',tideChapters)
const trainLines=Array.from({length:120},(_,i)=>`Carriage ${i} rocks gently as the night train crosses the ${gates[i%8]} junction.`)
function manifest(texts,anchor,timed=true){
  const sentences=texts.map((text,i)=>({id:i,text,chapter_index:i>>1,paragraph_index:i>>1,start_ms:timed?2500*i:0,end_ms:timed?2500*(i+1):0,anchor:anchor(i,text)}))
  return {duration_ms:timed?10000:0,chapters:[{title:'Arrival',sentence_start:0,end_ms:timed?5000:0},{title:'Departure',sentence_start:2,end_ms:timed?10000:0}],sentences}
}
const lines=['The door opened.','A bird flew out.','The hall was cold.','Rain began to fall.']
const manifests={
  [story.id]:manifest(lines,()=>({})),
  [other.id]:manifest(['Shelves lined the wall.','Dust settled.','A clock ticked.','Night came.'],()=>({})),
  [paper.id]:manifest(['Page one begins.','Page one ends.','Page two begins.','Page two ends.'],i=>({pdf:{page_number:1+(i>>1),bbox:[.1,.1+.1*(i%2),.8,.15+.1*(i%2)]}})),
  [lantern.id]:manifest(['The lamp was lit.','The wick burned low.','The tide came in.','The boats rose.'],(i,text)=>({epub:{href:'OEBPS/c'+(1+(i>>1))+'.xhtml',progression:(i%2)/2,quote:{exact:text,prefix:'',suffix:''}}}),false),
  [walk.id]:long(steps,i=>i>>2,i=>i<20?0:1,['Out','Back'],()=>({})),
  [field.id]:long(['Page one opens.','Page one continues.','Page one closes.','Page two opens.','Page two continues.','Page two closes.','Page three opens.','Page three continues.','Page three closes.'],
    i=>i,i=>i<3?0:1,['Front','Findings'],i=>({pdf:{page_number:1+Math.floor(i/3),bbox:[.1,.1+.2*(i%3),.8,.15+.2*(i%3)]}})),
  [tides.id]:long(tideLines,i=>i,i=>i<6?0:1,['Morning','Evening'],i=>tideAnchors[i]),
  [train.id]:long(trainLines,i=>i>>2,i=>i<60?0:1,['Platform','Arrival'],()=>({}),5000)
}
// step ms per sentence (one second by default), with chapters split where chapterOf changes.
function long(texts,paragraphOf,chapterOf,titles,anchor,step=1000){
  const sentences=texts.map((text,i)=>({id:i,text,chapter_index:chapterOf(i),paragraph_index:paragraphOf(i),start_ms:step*i,end_ms:step*(i+1),anchor:anchor(i,text)}))
  const chapters=titles.map((title,n)=>({title,sentence_start:sentences.find(x=>x.chapter_index===n).id,end_ms:step*(sentences.filter(x=>x.chapter_index<=n).length)}))
  return {duration_ms:step*texts.length,chapters,sentences}
}
const rendered=m=>m.chapters.map((c,n)=>`<h1>${c.title}</h1><p>`+m.sentences.filter(s=>s.chapter_index===n).map(s=>`<span data-sid="s${s.id}" id="s${s.id}">${s.text}</span>`).join(' ')+'</p>').join('')
// assets logs each book file request with its Range header. audio logs the bytes served for each audio request.
const readyProcessing=()=>({location:'server',narration_engine:'kokoro',narration_voice:'am_michael',kokoro_model:'kokoro-v1.0.onnx',kokoro_ready:true,whisper_model:'ggml-small.en.bin',whisper_ready:true,whisper_cli_ready:true})
const net={offline:false,syncs:[],uploads:[],seq:0,assets:[],audio:[],chunk:0,processing:readyProcessing()}
const sounds={}
// Range requests let Chromium seek inside the synthetic WAV like the real server's media endpoint. With net.chunk set,
// a response stops after that many bytes, as a server may, so Chromium has to ask again for anything further.
function sound(route,bookId){
  const body=sounds[bookId]??=wav(manifests[bookId].duration_ms||10000),range=route.request().headers().range?.match(/bytes=(\d+)-(\d*)/)
  if(!range){
    net.audio.push({book:bookId,from:0,to:body.length-1})
    return route.fulfill({contentType:'audio/wav',headers:{'Accept-Ranges':'bytes'},body})
  }
  const from=+range[1],to=Math.min(range[2]?+range[2]:Infinity,net.chunk?from+net.chunk-1:Infinity,body.length-1)
  if(from>=body.length)return route.fulfill({status:416,headers:{'Content-Range':`bytes */${body.length}`}})
  net.audio.push({book:bookId,from,to})
  return route.fulfill({status:206,contentType:'audio/wav',headers:{'Accept-Ranges':'bytes','Content-Range':`bytes ${from}-${to}/${body.length}`},body:body.subarray(from,to+1)})
}

async function mock(context){
  await context.route('**/api/v1/**',async route=>{
    if(net.offline)return route.abort('internetdisconnected')
    const req=route.request(),path=new URL(req.url()).pathname.slice(8)
    const [, bookId, asset]=path.match(/^books\/([0-9a-f]{32})\/(\w+)$/)||[]
    if(asset)net.assets.push({book:bookId,asset,range:req.headers().range})
    if(path==='books'&&req.method()==='POST'){net.uploads.push(req.postDataBuffer().toString('latin1'));return route.fulfill({status:202,json:{book_id:id(9),events:'/api/v1/events'}})}
    if(path==='books')return route.fulfill({json:books})
    if(path==='health')return route.fulfill({json:{database:'ok',active_jobs:1,total_bytes:100e9,free_bytes:40e9,processing:net.processing}})
    if(path==='events')return route.fulfill({contentType:'text/event-stream',body:'retry: 600000\ndata: 1\n\n'})
    if(path==='sync'){
      const body=req.postDataJSON()
      net.syncs.push(body)
      return route.fulfill({json:{new_seq:++net.seq,acked:body.events.map(e=>e.event_id),changes:[]}})
    }
    if(asset==='manifest')return route.fulfill({json:manifests[bookId]})
    if(asset==='rendered')return route.fulfill({contentType:'text/html',body:rendered(manifests[bookId])})
    if(asset==='audio'&&bookId!==lantern.id)return sound(route,bookId)
    if(asset==='source'&&[story.id,other.id].includes(bookId))return route.fulfill({contentType:'text/plain',body:manifests[bookId].sentences.map(s=>s.text).join(' ')})
    if(asset==='source'&&bookId===paper.id)return route.fulfill({contentType:'application/pdf',body:pdf(['Page one begins.','Page two begins.'])})
    if(asset==='source'&&bookId===lantern.id)return route.fulfill({contentType:'application/epub+zip',body:epub})
    if(asset==='source'&&bookId===field.id)return route.fulfill({contentType:'application/pdf',body:pdf(['Page one opens.','Page two opens.','Page three opens.'])})
    if(asset==='source'&&bookId===tides.id)return route.fulfill({contentType:'application/epub+zip',body:tideBook})
    if(asset==='source'&&bookId===walk.id)return route.fulfill({contentType:'text/markdown',body:steps.join(' ')})
    return route.fulfill({status:404,json:{error:'not found'}})
  })
}
const outbox=page=>page.evaluate(()=>JSON.parse(localStorage.getItem('cadence:sync')||'{"outbox":[]}').outbox)
const status=page=>page.locator('.status').innerText()
async function fits(page,where){
  const bad=await page.evaluate(()=>{
    const w=document.documentElement.clientWidth
    const out=[...document.querySelectorAll('header button,header select,footer button,footer select,.tools > *,form[role=dialog],aside,.caption')]
      .filter(e=>{const r=e.getBoundingClientRect();return r.width>0&&(r.left<-1||r.right>w+1)}).map(e=>e.outerHTML.slice(0,80))
    if(document.documentElement.scrollWidth>w+1)out.push('page scrolls sideways: '+document.documentElement.scrollWidth+' > '+w)
    return out
  })
  assert.deepEqual(bad,[],where)
}
async function library(page){
  await page.getByRole('button',{name:'‹ Library'}).click()
  await page.locator('.card').first().waitFor()
}

const errors=[]
let current
try {
  const context=await browser.newContext({viewport:{width:1280,height:800}})
  await mock(context)
  const page=current=await context.newPage()
  page.on('pageerror',e=>errors.push(e.message))
  await page.goto(base)
  await page.locator('.card').first().waitFor()
  await page.waitForFunction(()=>document.querySelector('.status')?.textContent==='Synced')
  assert.match(await page.locator('article',{hasText:'Lantern Notes'}).innerText(),/Narrating 40%/)

  // Self-hosted processing notice, dynamic PC CLI hint, model readiness warning, and clean uploads.
  await page.getByRole('button',{name:'＋ Add book'}).click()
  assert.equal(await page.locator('select[name=provider]').count(),0,'no cloud provider dropdown')
  assert.equal(await page.locator('input[name=voice]').count(),0,'no cloud voice field')
  assert.equal(await page.locator('.allowance').count(),0,'no Google allowance banner')
  const initialForm=await page.locator('form[role=dialog]').innerText()
  assert.match(initialForm,/Processing on this server/)
  assert.match(initialForm,/local Kokoro \(am_michael\) narration on the Cadence server/)
  assert.doesNotMatch(initialForm,/Google|DeepInfra|Orpheus|Groq/i)
  assert.equal(await page.locator('.pc-hint code').innerText(),'cadence push --where pc "<book>"')
  assert.equal(await page.locator('.processing .warning').count(),0,'no missing-model warning when models are ready')
  await page.locator('.drop input[type=file]').setInputFiles({name:'My Sample.md',mimeType:'text/markdown',buffer:Buffer.from('# Synthetic\n\nA short line.')})
  assert.equal(await page.locator('.pc-hint code').innerText(),'cadence push --where pc "My Sample.md"')
  await page.locator('label',{hasText:'Companion audio'}).locator('input[type=file]').setInputFiles({name:'My Sample.m4b',mimeType:'audio/mp4',buffer:Buffer.from('fake')})
  assert.match(await page.locator('.processing').innerText(),/local Whisper alignment on the Cadence server/)
  assert.doesNotMatch(await page.locator('.processing').innerText(),/Groq/i)
  assert.equal(await page.locator('.pc-hint code').innerText(),'cadence push --where pc "My Sample.md" --audio "My Sample.m4b"')
  await page.getByRole('button',{name:'Close'}).click()

  // Clean upload payloads omit legacy cloud provider fields.
  await page.getByRole('button',{name:'＋ Add book'}).click()
  await page.locator('.drop input[type=file]').setInputFiles({name:'sample.md',mimeType:'text/markdown',buffer:Buffer.from('# Synthetic\n\nA short line.')})
  await page.getByRole('button',{name:'Add to library'}).click()
  await page.locator('form[role=dialog]').waitFor({state:'detached'})
  assert.match(net.uploads[0],/name="book"/)
  assert.doesNotMatch(net.uploads[0],/name="(provider|voice|title|author)"/)
  await page.getByRole('button',{name:'＋ Add book'}).click()
  await page.locator('.drop input[type=file]').setInputFiles({name:'sample.md',mimeType:'text/markdown',buffer:Buffer.from('# Synthetic')})
  await page.locator('input[name=title]').fill('Local Novel')
  await page.locator('input[name=author]').fill('A. Writer')
  await page.getByRole('button',{name:'Add to library'}).click()
  await page.locator('form[role=dialog]').waitFor({state:'detached'})
  assert.match(net.uploads[1],/name="title"\r\n\r\nLocal Novel\r\n/)
  assert.match(net.uploads[1],/name="author"\r\n\r\nA\. Writer\r\n/)
  assert.doesNotMatch(net.uploads[1],/name="(provider|voice)"/)

  // Missing server models surface a non-blocking status note for Kokoro and Whisper independently.
  net.processing={...readyProcessing(),kokoro_ready:false}
  await page.evaluate(()=>window.dispatchEvent(new Event('online')))
  await page.getByRole('button',{name:'＋ Add book'}).click()
  await page.locator('.drop input[type=file]').setInputFiles({name:'sample.md',mimeType:'text/markdown',buffer:Buffer.from('# Synthetic')})
  await page.locator('.processing .warning').waitFor()
  assert.match(await page.locator('.processing .warning').innerText(),/Server models not ready — run cadence models install on the server, or process on your PC with the CLI\./)
  assert.equal(await page.getByRole('button',{name:'Add to library'}).isDisabled(),false,'missing-model notice is non-blocking')
  await page.getByRole('button',{name:'Close'}).click()
  net.processing={...readyProcessing(),whisper_ready:false}
  await page.evaluate(()=>window.dispatchEvent(new Event('online')))
  await page.getByRole('button',{name:'＋ Add book'}).click()
  await page.locator('.drop input[type=file]').setInputFiles({name:'sample.md',mimeType:'text/markdown',buffer:Buffer.from('# Synthetic')})
  assert.equal(await page.locator('.processing .warning').count(),0,'Kokoro is ready when only Whisper model is missing')
  await page.locator('label',{hasText:'Companion audio'}).locator('input[type=file]').setInputFiles({name:'track.m4b',mimeType:'audio/mp4',buffer:Buffer.from('fake')})
  await page.locator('.processing .warning').waitFor()
  await page.getByRole('button',{name:'Close'}).click()
  net.processing={...readyProcessing(),whisper_cli_ready:false}
  await page.evaluate(()=>window.dispatchEvent(new Event('online')))
  await page.getByRole('button',{name:'＋ Add book'}).click()
  await page.locator('label',{hasText:'Companion audio'}).locator('input[type=file]').setInputFiles({name:'track.m4b',mimeType:'audio/mp4',buffer:Buffer.from('fake')})
  await page.locator('.processing .warning').waitFor()
  await page.getByRole('button',{name:'Close'}).click()
  net.processing=readyProcessing()
  await page.evaluate(()=>window.dispatchEvent(new Event('online')))

  // Book details display both legacy historical metadata and new self-hosted narration labels cleanly.
  await page.getByRole('button',{name:'Manage A Quiet Room'}).click()
  assert.match(await page.locator('form[role=dialog]').innerText(),/Narration: Kokoro · DeepInfra \(requested Auto: Google allowance exhausted\)/)
  await page.getByRole('button',{name:'Close'}).click()
  await page.getByRole('button',{name:'Manage Second Shelf'}).click()
  assert.match(await page.locator('form[role=dialog]').innerText(),/Narration: Kokoro · Michael \(am_michael\)/)
  await page.getByRole('button',{name:'Close'}).click()
  await page.getByRole('button',{name:'Manage Two Page Report'}).click()
  assert.match(await page.locator('form[role=dialog]').innerText(),/Narration: Companion recording \(local Whisper\)/)
  await page.getByRole('button',{name:'Close'}).click()

  // A passive open publishes nothing. Sentences flow as running text.
  await page.locator('.card',{hasText:'A Quiet Room'}).click()
  await page.locator('#line1').waitFor()
  await page.waitForTimeout(400)
  assert.deepEqual(await outbox(page),[])
  assert.ok(net.syncs.every(s=>!s.events.length))
  const [a,b]=await Promise.all([page.locator('#line0').boundingBox(),page.locator('#line1').boundingBox()])
  assert.equal(Math.round(a.y),Math.round(b.y),'sentences share a line')
  await page.locator('#line1').click()
  assert.equal(await page.locator('.spoken').innerText(),'A bird flew out.')
  await page.getByRole('button',{name:'Listening',exact:true}).click()
  assert.equal(await page.locator('.spoken').innerText(),'A bird flew out.')
  await page.getByRole('button',{name:'Bookmark',exact:true}).click()
  await page.getByRole('button',{name:'Reading',exact:true}).click()
  await page.locator('.paper #s1').waitFor()
  await page.getByRole('button',{name:'Listening',exact:true}).click()
  assert.equal(await page.locator('.spoken').innerText(),'A bird flew out.')
  await page.getByRole('button',{name:'Contents'}).click()
  await page.getByRole('button',{name:'Bookmarks',exact:true}).click()
  assert.match(await page.locator('.mark .entry').innerText(),/A bird flew out\.\s*Arrival/)
  await page.getByRole('button',{name:'Books',exact:true}).click()
  await page.locator('.entry',{hasText:'Second Shelf'}).click()
  await page.locator('.caption',{hasText:'Second Shelf'}).waitFor()
  await page.getByRole('button',{name:'Contents'}).click()
  await page.getByRole('button',{name:'Books',exact:true}).click()
  await page.locator('.entry',{hasText:'A Quiet Room'}).click()
  assert.equal(await page.locator('.spoken').innerText(),'A bird flew out.','position survives switching books')

  // PDF: the selected sentence opens its page, and page movement returns to Listening at that page.
  await library(page)
  await page.locator('.card',{hasText:'Two Page Report'}).click()
  await page.getByRole('button',{name:'Contents'}).click()
  await page.locator('.entry',{hasText:'Departure'}).click()
  assert.equal(await page.locator('.spoken').innerText(),'Page two begins.')
  await page.getByRole('button',{name:'Reading',exact:true}).click()
  await page.locator('.tools',{hasText:'2 / 2'}).waitFor()
  await page.locator('.flash').waitFor()
  await page.waitForFunction(()=>document.querySelector('canvas')?.width>0)
  await page.getByRole('button',{name:'‹',exact:true}).click()
  await page.getByRole('button',{name:'Reflow text'}).click()
  await page.locator('.paper [data-sid=s0]').waitFor()
  await page.getByRole('button',{name:'Listening',exact:true}).click()
  assert.equal(await page.locator('.spoken').innerText(),'Page one begins.')

  // EPUB before audio: Reading only, and paging records a reading position.
  await library(page)
  await page.locator('.card',{hasText:'Lantern Notes'}).click()
  assert.ok(await page.getByRole('button',{name:'Listening',exact:true}).isDisabled())
  await page.frameLocator('.reader iframe').getByText('The lamp was lit.').waitFor()
  await page.getByRole('button',{name:'Next ›'}).click()
  await page.frameLocator('.reader iframe').getByText('The tide came in.').waitFor()
  await page.waitForFunction(id=>JSON.parse(localStorage.getItem('cadence:sync')).records[id]?.sentence_id===2,lantern.id)

  // Offline: save a book, lose the network, keep reading and listening, then reconnect.
  await library(page)
  await page.getByRole('button',{name:'Manage A Quiet Room'}).click()
  await page.getByRole('button',{name:'Save offline'}).click()
  await page.locator('form[role=dialog]').waitFor({state:'detached'})
  assert.ok((await page.evaluate(()=>caches.keys())).includes('cadence-'+story.id))
  await page.waitForFunction(()=>!JSON.parse(localStorage.getItem('cadence:sync')).outbox.length)
  net.offline=true
  await context.setOffline(true)
  await page.waitForFunction(()=>document.querySelector('.status')?.textContent==='Offline')
  await page.locator('.card',{hasText:'Second Shelf'}).click()
  assert.match(await page.locator('[role=alert]').innerText(),/Offline\. Choose Save offline/)
  await library(page)
  await page.locator('.card',{hasText:'A Quiet Room'}).click()
  await page.locator('#line0').click()
  await page.getByRole('button',{name:'▶'}).click()
  await page.getByRole('button',{name:'Ⅱ'}).waitFor()
  await page.waitForTimeout(1200)
  await page.getByRole('button',{name:'Ⅱ'}).click()
  const queued=await outbox(page)
  const last=queued.find(e=>e.kind==='progress'&&e.book_id===story.id)
  assert.equal(last.sentence_id,0)
  assert.ok(last.audio_offset_ms>=700,'pause saves the playhead')
  await page.getByRole('button',{name:'Reading',exact:true}).click()
  await page.locator('.paper #s0').waitFor()
  await library(page)
  assert.match(await status(page),/^Offline · \d+ pending$/)
  net.offline=false
  await context.setOffline(false)
  await page.waitForFunction(()=>document.querySelector('.status')?.textContent==='Synced')
  assert.ok(net.syncs.some(s=>s.events.some(e=>e.event_id===last.event_id)))
  assert.deepEqual(await outbox(page),[])
  await context.close()

  // Listening -> reading -> listening away from the first sentence and page, for Markdown, PDF and EPUB.
  {
    const ctx=await browser.newContext({viewport:{width:1280,height:800}})
    await mock(ctx)
    const p=current=await ctx.newPage()
    p.on('pageerror',e=>errors.push(e.message))
    await p.goto(base)
    await p.locator('.card').first().waitFor()
    const tap=name=>p.getByRole('button',{name,exact:true}).click()
    // The newest local position, which stays after the outbox is acknowledged.
    const latest=id=>p.evaluate(id=>JSON.parse(localStorage.getItem('cadence:sync')||'{}').records?.[id],id)
    const playhead=()=>p.evaluate(()=>Math.round(document.querySelector('audio').currentTime*1000))
    // Plays into the middle of a sentence, then pauses.
    async function midway(sentence){
      await p.waitForFunction(()=>document.querySelector('audio')?.readyState>=1)
      await tap('▶')
      await p.waitForFunction(ms=>document.querySelector('audio').currentTime*1000>ms,sentence*1000+300)
      await tap('Ⅱ')
      await p.getByRole('button',{name:'▶',exact:true}).waitFor()
    }

    // Markdown: a clicked sentence in the second chapter, paused 300 ms or more into its audio.
    await p.locator('.card',{hasText:'Long Walk'}).click()
    await p.locator('#line1').waitFor()
    assert.equal(await latest(walk.id),undefined,'opening a book publishes nothing')
    await p.getByRole('button',{name:'Contents'}).click()
    await p.locator('.entry',{hasText:'Back'}).click()
    await p.locator('#line22').click()
    assert.equal(await p.locator('.spoken').innerText(),steps[22])
    await midway(22)
    const paused=await latest(walk.id)
    assert.equal(paused.sentence_id,22)
    assert.ok(paused.audio_offset_ms>22300&&paused.audio_offset_ms<23000,'pause inside sentence 22: '+paused.audio_offset_ms)
    await tap('Reading')
    await p.locator('.paper #s22').waitFor()
    const shown=await p.evaluate(()=>document.querySelector('#s22').getClientRects()[0].top-document.querySelector('.paper').getBoundingClientRect().top)
    assert.ok(shown>=0&&shown<60,'sentence 22 opens at the top of the reader: '+shown+' '+await p.evaluate(()=>{const b=document.querySelector('.paper');return [b.scrollTop,b.scrollHeight,b.clientHeight]}))
    await p.waitForTimeout(300)
    assert.equal((await latest(walk.id)).event_id,paused.event_id,'a passive reader open records nothing')
    await tap('Listening')
    assert.equal(await p.locator('.spoken').innerText(),steps[22])
    assert.ok(Math.abs(await playhead()-paused.audio_offset_ms)<=20,'listening resumes inside the sentence')
    // Intentional movement: a wheel scroll sets the sentence at the top of the view.
    await tap('Reading')
    await p.locator('.paper #s22').waitFor()
    await p.locator('.paper').hover()
    const before=await p.locator('.paper').evaluate(e=>e.scrollTop)
    await p.mouse.wheel(0,90)
    // Wait for the smooth scroll to finish, then find the first sentence that starts below the 20 px scroll padding.
    await p.waitForFunction(at=>document.querySelector('.paper').scrollTop>=at+89,before)
    const moved=await p.evaluate(()=>{
      const box=document.querySelector('.paper'),edge=box.getBoundingClientRect().top+20
      const lines=[...box.querySelectorAll('[data-sid]')]
      const i=lines.findIndex(e=>e.getBoundingClientRect().bottom>edge)
      const r=lines[i].getClientRects()
      const onlyEnds=(r.length<2||r[r.length-2].bottom<=edge)&&Math.abs(lines[i+1].getClientRects()[0].top-r[r.length-1].top)<2
      return i+(onlyEnds?1:0)
    })
    assert.ok(moved>22&&moved<=30,'a small scroll moves a few sentences forward, not back: s'+moved)
    await p.waitForFunction(([id,n])=>{
      const e=JSON.parse(localStorage.getItem('cadence:sync')).records[id]
      return e?.sentence_id===n&&e.last_mode==='reading'
    },[walk.id,moved])
    await tap('Listening')
    assert.equal(await p.locator('.spoken').innerText(),steps[moved])
    assert.equal(await playhead(),moved*1000,'reading movement starts audio at the sentence')

    // PDF: the middle sentence of page 2 opens page 2 with its highlight, and a page turn starts page 3.
    await library(p)
    await p.locator('.card',{hasText:'Field Report'}).click()
    await p.getByRole('button',{name:'Contents'}).click()
    await p.locator('.entry',{hasText:'Findings'}).click()
    await p.locator('#line4').click()
    await midway(4)
    const pdfPause=await latest(field.id)
    assert.equal(pdfPause.sentence_id,4)
    await tap('Reading')
    await p.locator('.tools',{hasText:'2 / 3'}).waitFor()
    const flash=await p.locator('.flash').evaluate(e=>[parseFloat(e.style.top),parseFloat(e.style.height)])
    assert.deepEqual(flash.map(Math.round),[30,5],'highlight covers sentence 4 on page 2')
    await p.waitForTimeout(300)
    assert.equal((await latest(field.id)).event_id,pdfPause.event_id,'a passive PDF open records nothing')
    await tap('Listening')
    assert.equal(await p.locator('.spoken').innerText(),'Page two continues.')
    assert.ok(Math.abs(await playhead()-pdfPause.audio_offset_ms)<=20)
    await tap('Reading')
    await p.locator('.tools',{hasText:'2 / 3'}).waitFor()
    await tap('›')
    await p.locator('.tools',{hasText:'3 / 3'}).waitFor()
    await tap('Reflow text')
    await p.locator('.paper [data-sid=s6]').waitFor()
    await tap('Listening')
    assert.equal(await p.locator('.spoken').innerText(),'Page three opens.')
    assert.equal(await playhead(),6000)

    // EPUB, scrolled: a sentence deep in the second section, then scrolling within the section.
    await library(p)
    await p.locator('.card',{hasText:'Tide Tables'}).click()
    await p.locator('#line1').waitFor()
    await p.getByRole('button',{name:'Contents'}).click()
    await p.locator('.entry',{hasText:'Evening'}).click()
    await p.locator('#line18').click()
    await midway(18)
    const epubPause=await latest(tides.id)
    assert.equal(epubPause.sentence_id,18)
    await tap('Reading')
    const frame=p.frameLocator('.reader iframe')
    const para=n=>frame.locator('body > p').nth(n-6)
    await para(18).waitFor()
    await p.waitForTimeout(500)
    const view=await p.locator('.reader > div').first().boundingBox()
    const at=await para(18).boundingBox()
    assert.ok(at.y>=view.y-1&&at.y<view.y+80,'EPUB opens with sentence 18 at the top: '+(at.y-view.y))
    assert.equal((await latest(tides.id)).event_id,epubPause.event_id,'a passive EPUB open records nothing')
    await tap('Listening')
    assert.equal(await p.locator('.spoken').innerText(),tideLines[18])
    assert.ok(Math.abs(await playhead()-epubPause.audio_offset_ms)<=20)
    await tap('Reading')
    await para(18).waitFor()
    await p.waitForTimeout(500)
    await p.mouse.move(view.x+view.width/2,view.y+view.height/2)
    await p.mouse.wheel(0,250)
    const readTo=await p.waitForFunction(([id,from])=>{
      const e=JSON.parse(localStorage.getItem('cadence:sync')).records[id]
      return e?.last_mode==='reading'&&e.sentence_id!==from&&e.sentence_id
    },[tides.id,18]).then(h=>h.jsonValue())
    await p.waitForTimeout(400)
    const box=await para(readTo).boundingBox(),prev=await para(readTo-1).boundingBox()
    assert.ok(box.y+box.height>view.y&&box.y<view.y+view.height,'recorded EPUB sentence is on screen: '+readTo)
    assert.ok(prev.y<view.y,'the sentence before it starts above the view: '+readTo)
    assert.ok(readTo>18&&readTo<=24,'small scroll stays near: '+readTo)
    await tap('Listening')
    assert.equal(await p.locator('.spoken').innerText(),tideLines[readTo])
    assert.equal(await playhead(),readTo*1000)
    // Opening points: a quote split by <em>, the second copy of a repeated sentence, and text around a <br>.
    for(const n of [16,20,22,10]){
      await p.locator('#line'+n).click()
      await tap('Reading')
      await para(n).waitFor()
      await p.waitForTimeout(400)
      const y=(await para(n).boundingBox()).y-view.y
      assert.ok(y>=-1&&y<80,`EPUB opens sentence ${n} at the top: ${y}`)
      await tap('Listening')
      assert.equal(await p.locator('#line'+n).getAttribute('aria-current'),'true','listening keeps sentence '+n)
    }
    // A page and font change should keep the selected passage and the in-sentence offset.
    await p.locator('#line18').click()
    await midway(18)
    const pausedPage=await latest(tides.id)
    await tap('Reading')
    await para(18).waitFor()
    await tap('Scroll')
    await tap('A+')
    await para(18).waitFor()
    await p.waitForTimeout(500)
    const pagedBox=await para(18).boundingBox()
    assert.ok(pagedBox.x<view.x+view.width&&pagedBox.x+pagedBox.width>view.x&&pagedBox.y<view.y+view.height&&pagedBox.y+pagedBox.height>view.y,
      'EPUB page still shows the paused paragraph after resizing')
    assert.equal((await latest(tides.id)).event_id,pausedPage.event_id)
    await tap('Listening')
    assert.equal(await p.locator('.spoken').innerText(),tideLines[18])
    assert.ok(Math.abs(await playhead()-pausedPage.audio_offset_ms)<=20)
    await ctx.close()
  }

  // Transfers. Reading fetches no audio. Listening streams byte ranges, and a seek fetches from its target instead of
  // reading through the recording. A book session downloads each reading file once, however often modes, reader
  // settings and chapters change, and leaving the book releases it.
  {
    const ctx=await browser.newContext({viewport:{width:1280,height:800}})
    await mock(ctx)
    const p=current=await ctx.newPage()
    p.on('pageerror',e=>errors.push(e.message))
    net.assets=[];net.audio=[];net.chunk=262144
    const tap=name=>p.getByRole('button',{name,exact:true}).click()
    const fetched=(bookId,asset)=>net.assets.filter(r=>r.book===bookId&&r.asset===asset)
    const served=()=>net.audio.filter(r=>r.book===train.id).reduce((n,r)=>n+r.to-r.from+1,0)
    const ranged=()=>fetched(train.id,'audio').every(r=>/^bytes=\d+-\d*$/.test(r.range))
    const until=async(test,what)=>{
      for(let n=0;n<100&&!test();n++)await p.waitForTimeout(50)
      assert.ok(test(),'timed out waiting for '+what)
    }
    const size=44+16*train.duration_ms
    await p.goto(base)
    await p.locator('.card').first().waitFor()
    // Night Train was last read at sentence 10, so it opens in Reading.
    await p.evaluate(id=>localStorage.setItem('cadence:sync',JSON.stringify({seq:0,outbox:[],records:{[id]:{event_id:'seed',kind:'progress',book_id:id,
      updated_at:'2026-12-11T10:00:00.000Z',device_name:'web',client_seq:1,chapter_index:0,sentence_id:10,audio_offset_ms:50000,last_mode:'reading'}}})),train.id)
    await p.locator('.card',{hasText:'Night Train'}).click()
    await p.locator('.paper #s10').waitFor()
    // A chapter jump while reading moves the playhead without loading audio.
    await p.getByRole('button',{name:'Contents'}).click()
    await p.locator('.entry',{hasText:'Arrival'}).click()
    await p.locator('.paper #s60').waitFor()
    await p.waitForTimeout(1000)
    assert.deepEqual(fetched(train.id,'audio'),[],'reading fetches no audio')
    assert.equal(fetched(train.id,'rendered').length,1)
    await tap('Listening')
    assert.equal(await p.locator('.spoken').innerText(),trainLines[60])
    await p.waitForFunction(()=>document.querySelector('audio').readyState>=1)
    await p.waitForTimeout(1000)
    assert.ok(ranged(),'every audio request asks for a byte range')
    const opened=served()
    assert.ok(opened<=4*net.chunk,`opening Listening read ${opened} of ${size} bytes`)
    assert.equal(await p.evaluate(()=>document.querySelector('audio').currentTime),300,'the audio waits at the reading position')
    // Seeking near the end requests bytes at the target, 16 bytes per millisecond after the 44-byte header.
    const target=560000,at=44+16*target
    await p.locator('input[aria-label=Position]').fill(String(target))
    await until(()=>net.audio.some(r=>r.book===train.id&&r.from>=at-net.chunk&&r.from<=at),'a range request at the seek target')
    await tap('▶')
    await p.waitForFunction(()=>document.querySelector('audio').currentTime>560.5)
    await tap('Ⅱ')
    assert.ok(ranged(),'every audio request asks for a byte range')
    const total=served()
    assert.ok(total<=opened+4*net.chunk,`opening, seeking 9 minutes and playing read ${total} of ${size} bytes`)
    assert.equal(await p.locator('.spoken').innerText(),trainLines[112])
    const range=fetched(train.id,'audio').map(r=>r.range)

    // EPUB: one source download through mode switches, a font change, the Pages layout and a chapter jump.
    await library(p)
    await p.locator('.card',{hasText:'Tide Tables'}).click()
    await p.locator('#line1').waitFor()
    const tide=n=>p.frameLocator('.reader iframe').getByText(tideLines[n]).waitFor()
    await tap('Reading')
    await tide(0)
    await tap('Listening')
    await tap('Reading')
    await tide(0)
    await tap('A+')
    await tide(0)
    await tap('Scroll')
    await tide(0)
    await p.getByRole('button',{name:'Contents'}).click()
    await p.locator('.entry',{hasText:'Evening'}).click()
    await tide(6)
    assert.equal(fetched(tides.id,'source').length,1,'one EPUB download per session')
    await library(p)
    await p.locator('.card',{hasText:'Tide Tables'}).click()
    await tide(6)
    assert.equal(fetched(tides.id,'source').length,2,'leaving the book released it')

    // PDF: one source download through page turns, reflow and mode switches.
    await library(p)
    await p.locator('.card',{hasText:'Field Report'}).click()
    await p.locator('#line1').waitFor()
    const drawn=()=>p.waitForFunction(()=>document.querySelector('canvas')?.width>0)
    await tap('Reading')
    await drawn()
    await tap('›')
    await p.locator('.tools',{hasText:'2 / 3'}).waitFor()
    await tap('Reflow text')
    await p.locator('.paper [data-sid=s0]').waitFor()
    await tap('Original PDF')
    await drawn()
    await tap('Listening')
    await tap('Reading')
    await drawn()
    assert.equal(fetched(field.id,'source').length,1,'one PDF download per session')

    // Markdown: one rendered download through mode switches and a chapter jump, and no source download.
    await library(p)
    await p.locator('.card',{hasText:'Long Walk'}).click()
    await p.locator('#line1').waitFor()
    await tap('Reading')
    await p.locator('.paper #s0').waitFor()
    await tap('Listening')
    await tap('Reading')
    await p.getByRole('button',{name:'Contents'}).click()
    await p.locator('.entry',{hasText:'Back'}).click()
    await p.locator('.paper #s20').waitFor()
    assert.equal(fetched(walk.id,'rendered').length,1,'one rendered download per session')
    assert.deepEqual(fetched(walk.id,'source'),[])

    // A saved book whose copy the browser evicted streams ranges instead of downloading the whole recording first.
    await library(p)
    await p.evaluate(id=>localStorage.setItem('cadence:offline',JSON.stringify([id])),train.id)
    const before=net.audio.length
    await p.locator('.card',{hasText:'Night Train'}).click()
    await p.waitForFunction(()=>document.querySelector('audio')?.readyState>=1)
    await p.waitForTimeout(500)
    assert.ok(ranged(),'every audio request asks for a byte range')
    assert.ok(net.audio.slice(before).every(r=>r.to-r.from<net.chunk),'no whole-file audio response')
    assert.doesNotMatch(await p.evaluate(()=>document.querySelector('audio').src),/^blob:/)
    console.log('transfers: open',opened,'after seek',total,'of',size,'bytes;',range.join(' '))
    net.chunk=0
    await ctx.close()
  }

  // Phone widths: nothing spills sideways in the library, dialogs, listening or reading.
  for(const [width,height] of [[320,640],[390,844]]){
    const phone=await browser.newContext({viewport:{width,height},isMobile:true,hasTouch:true,deviceScaleFactor:2})
    await mock(phone)
    const p=current=await phone.newPage()
    p.on('pageerror',e=>errors.push(e.message))
    await p.goto(base)
    await p.locator('.card').first().waitFor()
    assert.ok(await p.locator('.status').isVisible(),'sync state is visible on phones')
    await fits(p,width+' library')
    await p.evaluate(()=>localStorage.setItem('cadence:sync',JSON.stringify({seq:0,records:{},outbox:Array.from({length:12},(_,i)=>({event_id:'pending-'+i,kind:'bookmark',id:'mark-'+i,book_id:'1'.repeat(32),chapter_index:0,sentence_id:0,audio_offset_ms:0,last_mode:'reading',device_name:'web',client_seq:i,updated_at:'2026-12-11T10:00:00.000Z'}))})))
    net.offline=true
    await phone.setOffline(true)
    await p.waitForFunction(()=>document.querySelector('.status')?.textContent==='Offline · 12 pending')
    await fits(p,width+' offline library')
    net.offline=false
    await phone.setOffline(false)
    await p.waitForFunction(()=>document.querySelector('.status')?.textContent==='Synced')
    await p.getByRole('button',{name:'＋ Add book'}).click()
    await p.locator('.processing').waitFor()
    await p.locator('.pc-hint code').waitFor()
    await fits(p,width+' add dialog')
    await p.locator('.drop input[type=file]').setInputFiles({name:'Very_Long_Book_Title_Without_Spaces_For_Mobile_Overflow_Check.epub',mimeType:'application/epub+zip',buffer:Buffer.from('fake')})
    await p.locator('label',{hasText:'Companion audio'}).locator('input[type=file]').setInputFiles({name:'Very_Long_Companion_Audiobook_Recording_Filename_Check.m4b',mimeType:'audio/mp4',buffer:Buffer.from('fake')})
    await fits(p,width+' add dialog long filenames')
    await p.getByRole('button',{name:'Close'}).click()
    await p.getByRole('button',{name:'Manage A Quiet Room'}).click()
    await fits(p,width+' details')
    await p.getByRole('button',{name:'Close'}).click()
    await p.locator('.card',{hasText:'A Quiet Room'}).click()
    await p.locator('#line0').waitFor()
    await fits(p,width+' listening')
    await p.getByRole('button',{name:'Reading',exact:true}).click()
    await p.locator('.paper #s0').waitFor()
    await fits(p,width+' reading')
    await p.getByRole('button',{name:'Contents'}).click()
    await fits(p,width+' contents')
    await phone.close()
  }
  assert.deepEqual(errors,[])
  console.log('browser test passed')
} catch(e) {
  console.error('Visible text at failure:\n'+await current?.locator('body').innerText().catch(()=>''))
  throw e
} finally { await browser.close() }
