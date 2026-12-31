export type Change = {
  event_id:string; kind:'progress'|'bookmark'; id?:string; label?:string; deleted_at?:string
  book_id:string; chapter_index:number; sentence_id:number; audio_offset_ms:number
  client_seq:number; device_name:string; updated_at:string; last_mode:string
}
export type Book = {id:string;title:string;author:string;format:string;status:string;stage:string;progress_pct:number;error?:string;progress?:Change;duration_ms:number;readable:boolean;audio_size_bytes:number;updated_at:string
  audio_source?:string;voice?:string|null;requested_provider?:string|null;provider?:string|null;provider_reason?:string|null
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
// Whole-book time for a stored position. Positions saved before audio was ready carry zero offsets.
export function offset(lines:Sentence[],c:{sentence_id:number;audio_offset_ms:number}){
  const line=lines[Math.max(0,Math.min(c.sentence_id,lines.length-1))]
  if(!line)return 0
  const t=c.audio_offset_ms
  return t>=line.start_ms&&lines[active(lines,t)].start_ms===line.start_ms?t:line.start_ms
}
export type ProcessingHealth = {
  location?: string
  narration_engine?: string
  narration_voice?: string
  kokoro_model?: string
  kokoro_ready?: boolean
  whisper_model?: string
  whisper_ready?: boolean
  whisper_cli_ready?: boolean
}
export type Health = { total_bytes: number; free_bytes: number; processing?: ProcessingHealth }

const quote=(s:string)=>`"${s.replace(/[\\"$`]/g,'\\$&')}"`
// Exact quoted CLI command for processing a book (and optional companion audio) on the owner's PC.
export function pcCommand(bookName?:string,audioName?:string){
  const book=bookName?.trim()||'<book>'
  const audio=audioName?.trim()
  return `cadence push --where pc ${quote(book)}${audio?` --audio ${quote(audio)}`:''}`
}

const legacyLabels:Record<string,string>={
  auto:'Auto',
  'deepinfra-kokoro':'Kokoro · DeepInfra',
  'deepinfra-orpheus':'Orpheus · DeepInfra',
  'google-chirp3':'Chirp 3 HD · Google'
}
function kokoroLabel(voice?:string|null){
  const v=voice?.trim()
  return !v||v==='am_michael'?'Kokoro · Michael (am_michael)':`Kokoro · ${v}`
}
function providerLabel(p:string|null|undefined,voice?:string|null){
  if(!p)return 'Server default'
  if(p==='kokoro')return kokoroLabel(voice)
  return legacyLabels[p]??p
}
// Short narration summary for book details: supports both self-hosted Kokoro/Whisper and historical library records.
export function narrator(b:Pick<Book,'requested_provider'|'provider'|'provider_reason'|'fallback_provider'|'fallback_from_sentence'|'audio_source'|'voice'>){
  if(b.audio_source==='human')return 'Companion recording (local Whisper)'
  if(b.provider==='kokoro'||b.audio_source==='tts:kokoro'){
    const asked=b.requested_provider&&b.requested_provider!=='kokoro'?'requested '+providerLabel(b.requested_provider):''
    const why=[asked,b.provider_reason?.trim()].filter(Boolean).join(': ')
    const next=b.fallback_provider&&b.fallback_from_sentence!=null?
      `, then ${providerLabel(b.fallback_provider)} from sentence ${b.fallback_from_sentence+1}`:''
    return kokoroLabel(b.voice)+next+(why?` (${why})`:'')
  }
  if(!b.provider&&!b.requested_provider&&!b.provider_reason)return
  const asked=b.requested_provider!==undefined&&(b.requested_provider||'')!==(b.provider||'')?'requested '+providerLabel(b.requested_provider):''
  const why=[asked,b.provider_reason?.trim()].filter(Boolean).join(': ')
  const first=b.provider&&b.provider!=='auto'?providerLabel(b.provider,b.voice):'Narration pending'
  const next=b.fallback_provider&&b.fallback_from_sentence!=null?
    `, then ${providerLabel(b.fallback_provider)} from sentence ${b.fallback_from_sentence+1}`:''
  return first+next+(why?` (${why})`:'')
}
export function message(e:unknown){return e instanceof Error?e.message:String(e)}
