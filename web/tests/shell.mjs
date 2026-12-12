// Production shell check. Run after npm run build, against npx vite preview --host 127.0.0.1 --port 4173 --strictPort
// The service worker exists only in the build. API responses are mocked with a synthetic book.
import {chromium} from 'playwright-core'
import assert from 'node:assert/strict'
const base=process.env.BASE_URL||'http://127.0.0.1:4173/'
const browser=await chromium.launch({executablePath:process.env.CHROMIUM||'/usr/bin/chromium'})
const id='1'.repeat(32)
const story={id,title:'A Quiet Room',author:'Synthetic Author',format:'md',readable:true,status:'READY',stage:'Ready',progress_pct:100,updated_at:'2026-12-11T10:00:00.000Z',duration_ms:5000,audio_size_bytes:10}
const sentences=['The door opened.','A bird flew out.'].map((text,i)=>({id:i,text,chapter_index:0,paragraph_index:0,start_ms:2500*i,end_ms:2500*(i+1),anchor:{}}))
// 1x1 PNG
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==','base64')
let offline=false, navs=0
const ctx=await browser.newContext()
await ctx.route('**/*',route=>{
  const u=new URL(route.request().url())
  if(offline)return route.abort('internetdisconnected')
  if(!u.pathname.startsWith('/api/')){if(u.pathname==='/')navs++;return route.continue()}
  const p=u.pathname.slice(8)
  if(p==='books')return route.fulfill({json:[story]})
  if(p==='health')return route.fulfill({json:{total_bytes:1e9,free_bytes:5e8}})
  if(p==='sync')return route.fulfill({json:{new_seq:1,acked:[],changes:[]}})
  if(p==='events')return route.fulfill({contentType:'text/event-stream',body:'retry: 600000\ndata: 1\n\n'})
  if(p.endsWith('/manifest'))return route.fulfill({json:{duration_ms:5000,chapters:[{title:'Arrival',sentence_start:0,end_ms:5000}],sentences}})
  if(p.endsWith('/rendered'))return route.fulfill({contentType:'text/html',body:'<p><span data-sid="s0" id="s0">The door opened.</span> <span data-sid="s1" id="s1">A bird flew out.</span></p>'})
  if(p.endsWith('/source'))return route.fulfill({contentType:'text/markdown',body:'The door opened. A bird flew out.'})
  if(p.endsWith('/audio'))return route.fulfill({contentType:'audio/wav',body:Buffer.from('RIFF')})
  if(p.endsWith('/cover'))return route.fulfill({contentType:'image/png',body:png})
  return route.fulfill({status:404})
})
try {
const page=await ctx.newPage()
const errors=[];page.on('pageerror',e=>errors.push(e.message))
await page.goto(base)
await page.evaluate(()=>navigator.serviceWorker.ready)
await page.reload()
await page.waitForFunction(()=>navigator.serviceWorker.controller)
await page.locator('.card').waitFor()
await page.getByRole('button',{name:'Manage A Quiet Room'}).click()
await page.getByRole('button',{name:'Save offline'}).click()
await page.locator('form[role=dialog]').waitFor({state:'detached'})
const before=navs
await page.reload()
assert.ok(navs>before,'online navigation reaches the network')
offline=true
await ctx.setOffline(true)
await page.reload()
await page.locator('.card').waitFor()
await page.waitForFunction(()=>document.querySelector('.status')?.textContent==='Offline')
await page.waitForFunction(()=>{const i=document.querySelector('.cover img');return i&&i.complete&&i.naturalWidth===1})
await page.locator('.card').click()
await page.getByRole('button',{name:'Reading',exact:true}).click()
await page.locator('.paper #s1').waitFor()
assert.deepEqual(errors,[])
console.log('offline shell check passed')
} finally { await browser.close() }
