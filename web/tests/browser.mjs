// Run against a local Vite dev server: npm run dev -- --host 127.0.0.1 --port 5173 --strictPort
// Every API response is mocked with synthetic books, so the browser never contacts a real library.
import {chromium} from 'playwright-core'
import assert from 'node:assert/strict'
import {crc32} from 'node:zlib'

const base=process.env.BASE_URL||'http://127.0.0.1:5173/'
const browser=await chromium.launch({executablePath:process.env.CHROMIUM||'/usr/bin/chromium',args:['--autoplay-policy=no-user-gesture-required']})

function wav(ms){
  const n=8*ms,b=Buffer.alloc(44+2*n)
  b.write('RIFF',0);b.writeUInt32LE(36+2*n,4);b.write('WAVEfmt ',8);b.writeUInt32LE(16,16);b.writeUInt16LE(1,20);b.writeUInt16LE(1,22)
  b.writeUInt32LE(8000,24);b.writeUInt32LE(16000,28);b.writeUInt16LE(2,32);b.writeUInt16LE(16,34);b.write('data',36);b.writeUInt32LE(2*n,40)
  return b
}
function pdf(pages){
  const o=['','<< /Type /Catalog /Pages 2 0 R >>','','<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>']
  pages.forEach((text,i)=>{
    const stream=`BT /F1 24 Tf 72 700 Td (${text}) Tj ET`
    o.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents ${5+2*i} 0 R >>`,
      `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`)
  })
  o[2]=`<< /Type /Pages /Kids [${pages.map((_,i)=>4+2*i+' 0 R').join(' ')}] /Count ${pages.length} >>`
  let out='%PDF-1.4\n'
  const at=[]
  for(let i=1;i<o.length;i++){at.push(out.length);out+=`${i} 0 obj\n${o[i]}\nendobj\n`}
  const xref=out.length
  out+=`xref\n0 ${o.length}\n0000000000 65535 f \n`+at.map(n=>String(n).padStart(10,'0')+' 00000 n \n').join('')
  return Buffer.from(out+`trailer\n<< /Size ${o.length} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`,'latin1')
}
function zip(entries){
  const local=[],central=[]
  let offset=0
  for(const [name,text] of entries){
    const data=Buffer.from(text),n=Buffer.from(name),crc=crc32(data)
    const h=Buffer.alloc(30),c=Buffer.alloc(46)
    h.writeUInt32LE(0x04034b50,0);h.writeUInt16LE(20,4);h.writeUInt32LE(crc,14);h.writeUInt32LE(data.length,18);h.writeUInt32LE(data.length,22);h.writeUInt16LE(n.length,26)
    c.writeUInt32LE(0x02014b50,0);c.writeUInt16LE(20,4);c.writeUInt16LE(20,6);c.writeUInt32LE(crc,16);c.writeUInt32LE(data.length,20);c.writeUInt32LE(data.length,24);c.writeUInt16LE(n.length,28);c.writeUInt32LE(offset,42)
    local.push(h,n,data);central.push(c,n);offset+=30+n.length+data.length
  }
  const dir=Buffer.concat(central),end=Buffer.alloc(22)
  end.writeUInt32LE(0x06054b50,0);end.writeUInt16LE(entries.length,8);end.writeUInt16LE(entries.length,10);end.writeUInt32LE(dir.length,12);end.writeUInt32LE(offset,16)
  return Buffer.concat([...local,dir,end])
}
const xhtml=(title,body)=>`<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>${title}</title></head><body>${body}</body></html>`
const epub=zip([
  ['mimetype','application/epub+zip'],
  ['META-INF/container.xml','<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>'],
  ['OEBPS/content.opf','<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">synthetic</dc:identifier><dc:title>Lantern Notes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>'],
  ['OEBPS/nav.xhtml',xhtml('Contents','<nav epub:type="toc" xmlns:epub="http://www.idpf.org/2007/ops"><ol><li><a href="c1.xhtml">Lamps</a></li><li><a href="c2.xhtml">Tides</a></li></ol></nav>')],
  ['OEBPS/c1.xhtml',xhtml('Lamps','<h1>Lamps</h1><p>The lamp was lit. The wick burned low.</p>')],
  ['OEBPS/c2.xhtml',xhtml('Tides','<h1>Tides</h1><p>The tide came in. The boats rose.</p>')]
])

const id=n=>String(n).repeat(32)
const book=(n,o)=>({id:id(n),author:'Synthetic Author',readable:true,status:'READY',stage:'Ready',progress_pct:100,updated_at:'2026-12-11T10:00:00.000Z',duration_ms:10000,audio_size_bytes:160044,...o})
const story=book(1,{title:'A Quiet Room',format:'md',requested_provider:'auto',provider:'deepinfra-kokoro',provider_reason:'Google allowance exhausted'})
const other=book(2,{title:'Second Shelf',format:'txt'})
const paper=book(3,{title:'Two Page Report',format:'pdf'})
const lantern=book(4,{title:'Lantern Notes',format:'epub',status:'PROCESSING',stage:'Narrating',progress_pct:40,duration_ms:0})
const books=[story,other,paper,lantern]
function manifest(texts,anchor,timed=true){
  const sentences=texts.map((text,i)=>({id:i,text,chapter_index:i>>1,paragraph_index:i>>1,start_ms:timed?2500*i:0,end_ms:timed?2500*(i+1):0,anchor:anchor(i,text)}))
  return {duration_ms:timed?10000:0,chapters:[{title:'Arrival',sentence_start:0,end_ms:timed?5000:0},{title:'Departure',sentence_start:2,end_ms:timed?10000:0}],sentences}
}
const lines=['The door opened.','A bird flew out.','The hall was cold.','Rain began to fall.']
const manifests={
  [story.id]:manifest(lines,()=>({})),
  [other.id]:manifest(['Shelves lined the wall.','Dust settled.','A clock ticked.','Night came.'],()=>({})),
  [paper.id]:manifest(['Page one begins.','Page one ends.','Page two begins.','Page two ends.'],i=>({pdf:{page_number:1+(i>>1),bbox:[.1,.1+.1*(i%2),.8,.15+.1*(i%2)]}})),
  [lantern.id]:manifest(['The lamp was lit.','The wick burned low.','The tide came in.','The boats rose.'],(i,text)=>({epub:{href:'OEBPS/c'+(1+(i>>1))+'.xhtml',progression:(i%2)/2,quote:{exact:text,prefix:'',suffix:''}}}),false)
}
const rendered=m=>m.chapters.map((c,n)=>`<h1>${c.title}</h1><p>`+m.sentences.filter(s=>s.chapter_index===n).map(s=>`<span data-sid="s${s.id}" id="s${s.id}">${s.text}</span>`).join(' ')+'</p>').join('')
const net={offline:false,syncs:[],uploads:[],seq:0}
const audio=wav(10000)

async function mock(context){
  await context.route('**/api/v1/**',async route=>{
    if(net.offline)return route.abort('internetdisconnected')
    const req=route.request(),path=new URL(req.url()).pathname.slice(8)
    const [, bookId, asset]=path.match(/^books\/([0-9a-f]{32})\/(\w+)$/)||[]
    if(path==='books'&&req.method()==='POST'){net.uploads.push(req.postDataBuffer().toString('latin1'));return route.fulfill({status:202,json:{book_id:id(9),events:'/api/v1/events'}})}
    if(path==='books')return route.fulfill({json:books})
    if(path==='health')return route.fulfill({json:{database:'ok',active_jobs:1,total_bytes:100e9,free_bytes:40e9,tts:{google_enabled:true,google_limit_chars:1000000,google_reserved_chars:250000,google_remaining_chars:600000}}})
    if(path==='events')return route.fulfill({contentType:'text/event-stream',body:'retry: 600000\ndata: 1\n\n'})
    if(path==='sync'){
      const body=req.postDataJSON()
      net.syncs.push(body)
      return route.fulfill({json:{new_seq:++net.seq,acked:body.events.map(e=>e.event_id),changes:[]}})
    }
    if(asset==='manifest')return route.fulfill({json:manifests[bookId]})
    if(asset==='rendered')return route.fulfill({contentType:'text/html',body:rendered(manifests[bookId])})
    if(asset==='audio'&&bookId!==lantern.id)return route.fulfill({contentType:'audio/wav',body:audio})
    if(asset==='source'&&[story.id,other.id].includes(bookId))return route.fulfill({contentType:'text/plain',body:manifests[bookId].sentences.map(s=>s.text).join(' ')})
    if(asset==='source'&&bookId===paper.id)return route.fulfill({contentType:'application/pdf',body:pdf(['Page one begins.','Page two begins.'])})
    if(asset==='source'&&bookId===lantern.id)return route.fulfill({contentType:'application/epub+zip',body:epub})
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

  // Narration choices: Auto and the server default never carry a voice name.
  await page.getByRole('button',{name:'＋ Add book'}).click()
  const options=await page.locator('select[name=provider] option').evaluateAll(o=>o.map(x=>[x.value,x.textContent]))
  assert.deepEqual(options.map(o=>o[0]),['','auto','deepinfra-kokoro','deepinfra-orpheus','google-chirp3'])
  assert.match(options[1][1],/Auto.*Google.*DeepInfra/)
  await page.locator('.drop input[type=file]').setInputFiles({name:'sample.md',mimeType:'text/markdown',buffer:Buffer.from('# Synthetic\n\nA short line.')})
  await page.locator('select[name=provider]').selectOption('google-chirp3')
  await page.locator('input[name=voice]').fill('en-US-Chirp3-HD-Aoede')
  await page.locator('select[name=provider]').selectOption('auto')
  assert.equal(await page.locator('input[name=voice]').count(),0)
  await page.locator('select[name=provider]').selectOption('google-chirp3')
  assert.equal(await page.locator('input[name=voice]').inputValue(),'','voice resets with the provider')
  await page.locator('select[name=provider]').selectOption('auto')
  const form=await page.locator('form[role=dialog]').innerText()
  assert.match(form,/Google allowance: 600K characters left of 1M, 250K reserved/)
  assert.match(form,/conservative local count/)
  assert.match(form,/narrator changes partway through/)
  await page.locator('select[name=provider]').selectOption('deepinfra-kokoro')
  assert.equal(await page.locator('.allowance').count(),0,'no Google allowance for a DeepInfra choice')
  await page.locator('select[name=provider]').selectOption('auto')
  await page.getByRole('button',{name:'Add to library'}).click()
  await page.locator('form[role=dialog]').waitFor({state:'detached'})
  assert.match(net.uploads[0],/name="provider"\r\n\r\nauto\r\n/)
  assert.doesNotMatch(net.uploads[0],/name="(voice|title|author)"/)
  await page.getByRole('button',{name:'＋ Add book'}).click()
  await page.locator('.drop input[type=file]').setInputFiles({name:'sample.md',mimeType:'text/markdown',buffer:Buffer.from('# Synthetic')})
  await page.locator('select[name=provider]').selectOption('google-chirp3')
  await page.locator('input[name=voice]').fill('en-US-Chirp3-HD-Aoede')
  await page.getByRole('button',{name:'Add to library'}).click()
  await page.locator('form[role=dialog]').waitFor({state:'detached'})
  assert.match(net.uploads[1],/name="voice"\r\n\r\nen-US-Chirp3-HD-Aoede\r\n/)

  // Book details name the provider used and why it differs from the request.
  await page.getByRole('button',{name:'Manage A Quiet Room'}).click()
  assert.match(await page.locator('form[role=dialog]').innerText(),/Narration: Kokoro · DeepInfra \(requested Auto: Google allowance exhausted\)/)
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
    await p.locator('select[name=provider]').selectOption('auto')
    await p.locator('.allowance').waitFor()
    await fits(p,width+' add dialog')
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
