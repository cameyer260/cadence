import {test} from 'node:test'
import assert from 'node:assert/strict'
import {write,read,position,sync,upload} from '../src/api.ts'

const storage=new Map()
Object.defineProperty(globalThis,'localStorage',{value:{
 getItem:key=>storage.get(key),setItem:(key,value)=>storage.set(key,value)
}})
test('lost connection and a new edit during acknowledgement',async()=>{
 const event={book_id:'book',event_id:'first',kind:'progress',client_seq:1,updated_at:'2026-12-11T20:00:00.000Z'}
 write(event)
 globalThis.fetch=async()=>{throw Error('offline')}
 await assert.rejects(sync)
 assert.equal(read('sync').outbox.length,1)
 globalThis.fetch=async(url,opts)=>{
   assert.equal(JSON.parse(opts.body).events[0].event_id,'first')
   write({...event,event_id:'second',client_seq:2})
   return Response.json({new_seq:10,acked:['first'],changes:[event]})
 }
 await sync()
 assert.equal(position({id:'book'}).event_id,'second')
 assert.equal(read('sync').outbox[0].event_id,'second')
 assert.equal(read('sync').seq,10)
})
test('large paired upload uses bounded chunks then completes once',async()=>{
 const chunks=[]
 let final
 globalThis.fetch=async(path,opts)=>{
  assert.equal(opts.headers['X-Device-Name'],'web')
  if(path.endsWith('uploads'))return Response.json({upload_id:JSON.parse(opts.body).file_role,chunk_size_bytes:10000000})
  if(path.endsWith('complete')){final=JSON.parse(opts.body);return Response.json({book_id:'done'})}
  chunks.push(opts.body.size)
  return new Response(null,{status:204})
 }
 const a=new File([new Uint8Array(50000001)],'story.mp3')
 const b=new File(['one'],'story.md')
 const state=[]
 const r=await upload(b,a,{title:'Novel'},n=>state.push(n))
 assert.equal(r.book_id,'done')
 assert.deepEqual(chunks,[3,...Array(5).fill(10000000),1])
 assert.equal(final.audio_id,'audio')
 assert.equal(state.at(-1),100)
})
test('direct upload omits blank fields and sends only book metadata',async()=>{
 let form
 globalThis.fetch=async(path,opts)=>{form=opts.body;return Response.json({book_id:'small'})}
 await upload(new File(['hello'],'note.md'),undefined,{title:' My Note ',author:''},()=>{})
 assert.deepEqual([...form.keys()].sort(),['book','title'])
 assert.equal(form.get('title'),'My Note')
 assert.equal(form.get('provider'),null)
 assert.equal(form.get('voice'),null)
 await upload(new File(['hello'],'note.md'),undefined,{title:' ',author:''},()=>{})
 assert.deepEqual([...form.keys()],['book'])
})
