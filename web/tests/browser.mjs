// Run against a local Vite dev server. The browser never contacts a real library.
import {chromium} from 'playwright-core'
import assert from 'node:assert/strict'
const browser=await chromium.launch({executablePath:process.env.CHROMIUM||'/usr/bin/chromium'})
try {
  const page=await browser.newPage()
  const errors=[]
  page.on('pageerror',e=>errors.push(e.message))
  const story={id:'a'.repeat(32),title:'A quiet room',author:'Demo',format:'md',readable:true,status:'READY',updated_at:'2026-12-11',duration_ms:5000}
  const sentences=['The door opened.','A bird flew out.'].map((text,id)=>({
    text,id,chapter_index:0,paragraph_index:0,start_ms:2500*id,end_ms:2500*(id+1)
  }))
  await page.route('**/api/v1/**',route=>{
    const path=new URL(route.request().url()).pathname
    if(path.endsWith('/books'))return route.fulfill({json:[story]})
    if(path.endsWith('/health'))return route.fulfill({json:{total_bytes:100000000,free_bytes:40000000}})
    if(path.endsWith('/sync'))return route.fulfill({json:{new_seq:0,changes:[],acked:[]}})
    if(path.endsWith('/manifest'))return route.fulfill({json:{duration_ms:5000,chapters:[{title:'Arrival',sentence_start:0,end_ms:5000}],sentences}})
    if(path.endsWith('/rendered'))return route.fulfill({body:'<p><span data-sid="s1" id="s1">A bird flew out.</span></p>'})
    if(path.endsWith('/events'))return route.fulfill({contentType:'text/event-stream',body:'data: 1\n\n'})
    return route.fulfill({status:404})
  })
  await page.goto('http://127.0.0.1:5173/')
  await page.locator('.card').click()
  await page.getByText('A bird flew out.',{exact:true}).click()
  assert.equal(await page.locator('.spoken').innerText(),'A bird flew out.')
  await page.getByRole('button',{name:'Bookmark',exact:true}).click()
  await page.getByRole('button',{name:'Reading',exact:true}).click()
  await page.locator('#s1').waitFor()
  await page.setViewportSize({width:390,height:844})
  await page.getByRole('button',{name:'Contents'}).click()
  await page.getByRole('button',{name:'Bookmarks',exact:true}).click()
  await page.locator('.entry').first().waitFor()
  assert.deepEqual(errors,[])
} finally { await browser.close() }
