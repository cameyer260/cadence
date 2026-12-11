export type Change = {
  event_id:string; kind:'progress'|'bookmark'; id?:string; label?:string; deleted_at?:string
  book_id:string; chapter_index:number; sentence_id:number; audio_offset_ms:number
  client_seq:number; device_name:string; updated_at:string; last_mode:string
}
export type Book = {id:string;title:string;author:string;format:string;status:string;stage:string;progress_pct:number;error?:string;progress?:Change;duration_ms:number;readable:boolean;audio_size_bytes:number;updated_at:string}
export type Sentence = {id:number;chapter_index:number;paragraph_index:number;text:string;start_ms:number;end_ms:number;
  anchor:{pdf?:{page_number:number;bbox:number[]};epub?:{href:string;progression:number;quote:{exact:string;prefix:string;suffix:string}}}}
export type Manifest = {sentences:Sentence[];chapters:{title:string;sentence_start:number;end_ms:number}[];duration_ms:number}

export function active(lines:Sentence[],ms:number){
  let lo=0,hi=lines.length
  while(lo<hi){
    const mid=(lo+hi)>>1;
    if(lines[mid].start_ms<=ms)lo=mid+1;else hi=mid
  }
  return Math.max(0,lo-1)
}
export function newer(a:Change|undefined,b:Change|undefined){
  if(!a || !b)return a||b
  if(a.updated_at!==b.updated_at)return a.updated_at>b.updated_at?a:b
  if(a.client_seq!==b.client_seq)return a.client_seq>b.client_seq?a:b
  return a.event_id>b.event_id?a:b
}
export function clock(ms:number){
  const sec=Math.max(0,Math.floor(ms/1000))
  return [Math.floor(sec/3600),Math.floor(sec/60)%60,sec%60].slice(sec>=3600?0:1).map((v,i)=>i?String(v).padStart(2,'0'):v).join(':')
}
