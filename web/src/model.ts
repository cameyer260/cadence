export type Change = {
  event_id:string; kind:'progress'|'bookmark'; id?:string; label?:string; deleted_at?:string
  book_id:string; chapter_index:number; sentence_id:number; audio_offset_ms:number
  client_seq:number; device_name:string; updated_at:string; last_mode:string
}
export type Book = {id:string;title:string;author:string;format:string;status:string;stage:string;progress_pct:number;error?:string;progress?:Change;duration_ms:number;readable:boolean;audio_size_bytes:number;updated_at:string
  audio_source?:string;requested_provider?:string|null;provider?:string|null;provider_reason?:string|null
  fallback_provider?:string|null;fallback_from_sentence?:number|null}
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
export const providers=[
  {value:'',label:'Server default',voice:''},
  {value:'auto',label:'Auto · Google allowance, then DeepInfra',voice:''},
  {value:'deepinfra-kokoro',label:'Kokoro · DeepInfra',voice:'am_michael'},
  {value:'deepinfra-orpheus',label:'Orpheus · DeepInfra',voice:'tara'},
  {value:'google-chirp3',label:'Chirp 3 HD · Google',voice:'en-US-Chirp3-HD-Aoede'}
]
// Upload fields for narration. A voice is provider-specific, so it is sent only with an explicit provider.
// Auto and the server default may fall back to another provider, where a Google voice name would be invalid.
export function narration(provider:string,voice:string,paired:boolean):Record<string,string>{
  if(paired)return {}
  const p=provider.trim(),v=voice.trim()
  const explicit=providers.some(x=>x.voice&&x.value===p)
  return {...(p?{provider:p}:{}),...(explicit&&v?{voice:v}:{})}
}
// Whole-book time for a stored position. Positions saved before audio was ready carry zero offsets.
export function offset(lines:Sentence[],c:{sentence_id:number;audio_offset_ms:number}){
  const line=lines[Math.max(0,Math.min(c.sentence_id,lines.length-1))]
  if(!line)return 0
  const t=c.audio_offset_ms
  return t>=line.start_ms&&lines[active(lines,t)].start_ms===line.start_ms?t:line.start_ms
}
export type Allowance = {default_provider?:string;fallback_provider?:string;google_enabled?:boolean;google_limit_chars?:number;google_reserved_chars?:number;google_remaining_chars?:number}
export type Health = {total_bytes:number;free_bytes:number;tts?:Allowance}
const count=new Intl.NumberFormat('en',{notation:'compact',maximumFractionDigits:1})
const num=(n:unknown)=>typeof n==='number'&&Number.isFinite(n)?Math.max(0,n):undefined
// The server's Google allowance, for providers that may use Google. Undefined when the server does not report it.
export function allowance(tts:Allowance|undefined){
  if(!tts||typeof tts.google_enabled!=='boolean')return
  if(!tts.google_enabled)return 'Google narration is off on this server.'
  const limit=num(tts.google_limit_chars),reserved=num(tts.google_reserved_chars)
  const left=num(tts.google_remaining_chars)??(limit!==undefined&&reserved!==undefined?Math.max(0,limit-reserved):undefined)
  if(left===undefined)return
  return `Google allowance: ${count.format(left)} characters left`+
    (limit!==undefined?` of ${count.format(limit)}`:'')+(reserved?`, ${count.format(reserved)} reserved`:'')+
    '. This conservative local count can differ from Google billing.'
}
const label=(p:string|null|undefined)=>p?providers.find(x=>x.value===p)?.label.replace(/ · Google allowance, then DeepInfra$/,'')??p:'Server default'
// Short narration summary for book details: the provider used, what was asked for and why they differ.
export function narrator(b:Pick<Book,'requested_provider'|'provider'|'provider_reason'|'fallback_provider'|'fallback_from_sentence'|'audio_source'>){
  if(b.audio_source==='human')return 'Companion recording'
  if(!b.provider&&!b.requested_provider&&!b.provider_reason)return
  const asked=b.requested_provider!==undefined&&(b.requested_provider||'')!==(b.provider||'')?'requested '+label(b.requested_provider):''
  const why=[asked,b.provider_reason?.trim()].filter(Boolean).join(': ')
  const first=b.provider&&b.provider!=='auto'?label(b.provider):'Narration pending'
  const next=b.fallback_provider&&b.fallback_from_sentence!=null?
    `, then ${label(b.fallback_provider)} from sentence ${b.fallback_from_sentence+1}`:''
  return first+next+(why?` (${why})`:'')
}
export function message(e:unknown){return e instanceof Error?e.message:String(e)}
