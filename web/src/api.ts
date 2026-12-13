import {newer,type Change,type Book} from './model.ts'
export const prefix='/api/v1/'
export const url=(id:string,asset:string)=>prefix+'books/'+id+'/'+asset
export async function request(path:string,method='GET',body?:unknown){
  const raw=body instanceof Blob || body instanceof FormData
  const response=await fetch(prefix+path,{method,redirect:'error',headers:{'X-Device-Name':'web',...(!raw&&body?{'Content-Type':'application/json'}:{})},body:raw?body:JSON.stringify(body)})
  if(!response.ok)throw Error((await response.json().catch(()=>null))?.error||response.statusText||'HTTP '+response.status)
  const content=await response.text()
  return content?JSON.parse(content):null
}
export async function upload(book:File,audio:File|undefined,fields:Record<string,string>,progress:(n:number)=>void){
  const meta:Record<string,string>=Object.fromEntries(Object.entries(fields).map(([k,v])=>[k,v.trim()]).filter(([,v])=>v))
  const total=book.size+(audio?.size||0)
  if(total<=50000000){
    const data=new FormData();
    data.set('book',book)
    if(audio)data.set('audio',audio)
    Object.entries(meta).forEach(([k,v])=>data.set(k,v))
    return request('books','POST',data)
  }
  let sent=0
  async function chunks(file:File,file_role:string){
    const {upload_id,chunk_size_bytes:size}=await request('uploads','POST',{filename:file.name,total_size_bytes:file.size,file_role})
    for(let offset=0;offset<file.size;offset+=size){
      const part=file.slice(offset,offset+size)
      for(let n=0;;n++){
        try{
          await request(`uploads/${upload_id}/chunks/${offset/size}`,'PUT',part);
          break
        }
        catch(e){if(n>=2)throw e;await new Promise(r=>setTimeout(r,1000))}
      }
      sent+=part.size;
      progress(Math.round(100*sent/total))
    }
    return upload_id
  }
  const key=await chunks(book,'book')
  return request('uploads/'+key+'/complete','POST',{...meta,audio_id:audio?await chunks(audio,'audio'):undefined})
}
export function read<T>(key:string,def:T):T{
  return JSON.parse(localStorage.getItem('cadence:'+key)||'null')??def
}
export function save(key:string,value:unknown){localStorage.setItem('cadence:'+key,JSON.stringify(value))}
type State={seq:number;outbox:Change[];records:Record<string,Change>}
const state=()=>read<State>('sync',{seq:0,outbox:[],records:{}})
function merge(s:State,c:Change){
  const k=c.kind==='progress'?c.book_id:c.id!
  s.records[k]=newer(s.records[k],c)!
}
export function write(c:Change){
  const s=state();
  merge(s,c)
  s.outbox=s.outbox.filter(x=>x.kind!==c.kind||x.book_id!==c.book_id||x.id!==c.id)
  s.outbox.push(c);
  save('sync',s)
}
export function position(b:Book){return newer(b.progress,state().records[b.id])}
export function bookmarks(id:string){
  return Object.values(state().records).filter(c=>c.book_id===id&&c.kind==='bookmark'&&!c.deleted_at)
}
let busy=false
export async function sync(){
  if(busy)return
  busy=true
  try{
    const s=state()
    const reply=await request('sync','POST',{since_seq:s.seq,events:s.outbox.slice(0,500)})
    const next=state()
    for(const c of reply.changes)if(c.event_id)merge(next,c)
    next.seq=reply.new_seq
    next.outbox=next.outbox.filter(c=>!reply.acked.includes(c.event_id))
    save('sync',next)
  }finally{busy=false}
}
export function pending(){return state().outbox.length}
export function offline(id:string){return read<string[]>('offline',[]).includes(id)}
export async function download(b:Book,remove=false,progress?:(done:number,total:number)=>void){
  const key='cadence-'+b.id
  if(remove)await caches.delete(key)
  else{
    const cache=await caches.open(key)
    const assets=['manifest','source','audio']
    if(['md','txt'].includes(b.format))assets.push('rendered')
    try{
      for(const [i,asset] of assets.entries()){
        progress?.(i,assets.length)
        const path=url(b.id,asset)
        const res=await fetch(path,{redirect:'error'}).catch(()=>{throw Error('Download interrupted. Check the connection and try again.')})
        if(!res.ok)throw Error('Download interrupted ('+asset+' returned '+res.status+')')
        await cache.put(path,res)
      }
    }catch(e){await caches.delete(key);throw e}
    // Artwork is optional. The service worker serves it from this cache when offline.
    await fetch(url(b.id,'cover'),{redirect:'error'}).then(r=>r.ok?cache.put(url(b.id,'cover'),r):undefined).catch(()=>{})
  }
  const ids=read<string[]>('offline',[]).filter(k=>k!==b.id)
  save('offline',remove?ids:[...ids,b.id])
}
// The open book's reading files, loaded once per session so mode switches, reader settings and jumps reuse them.
// Memory holds one book. Leaving it releases the files and drop frees resources such as a PDF worker.
// A failed load is forgotten, so the next view retries it.
type Kept={value:Promise<unknown>;drop?:(value:any)=>unknown}
let kept:{id:string;items:Map<string,Kept>}|undefined
export function keep<T>(id:string,item:string,load:()=>Promise<T>,drop?:(value:T)=>unknown):Promise<T>{
  if(kept?.id!==id){release();kept={id,items:new Map()}}
  const items=kept.items
  let entry=items.get(item)
  if(!entry){
    const value=load()
    entry={value,drop}
    items.set(item,entry)
    value.catch(()=>{if(items.get(item)===entry)items.delete(item)})
  }
  return entry.value as Promise<T>
}
export function release(id?:string){
  if(!kept||(id&&kept.id!==id))return
  for(const {value,drop} of kept.items.values())if(drop)value.then(drop).catch(()=>{})
  kept=undefined
}
export async function asset(id:string,item:string){
  const path=url(id,item)
  const res=(offline(id)&&await caches.match(path))||await fetch(path,{redirect:'error'}).catch(()=>{
    throw Error(navigator.onLine?'Unable to reach the library. Sign in again or retry.':'Offline. Choose Save offline in book details while connected to open this book without a connection.')
  })
  if(!res.ok)throw Error('Unable to open '+item+' (HTTP '+res.status+')')
  return res
}
