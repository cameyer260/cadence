import React,{useEffect,useRef,useState} from 'react'
import {type Book,type Manifest,type Change,active,clock,offset,message} from './model'
import {position,bookmarks,write,sync,asset,offline,url,read,save,release} from './api'
import Reader,{prepare} from './Reader'

type Props={book:Book;books:Book[];open:(b:Book)=>void;exit:()=>void}
export default function Player({book:b,books,open,exit}:Props){
  const [m,load]=useState<Manifest>(),[error,fail]=useState(''),[source,setSource]=useState('')
  useEffect(()=>{
    let live=true,blob=''
    // A book that opens in Reading fetches its text alongside the manifest.
    if(b.status!=='READY'||position(b)?.last_mode==='reading')prepare(b)
    async function start(){
      const manifest=await (await asset(b.id,'manifest')).json()
      if(!live)return
      load(manifest)
      if(b.status==='READY'){
        // A saved book plays from this device. Otherwise the audio element streams byte ranges. A missing
        // saved copy falls back to streaming rather than downloading the whole recording before playback.
        const saved=offline(b.id)&&await globalThis.caches?.match(url(b.id,'audio'))
        const data=saved&&await saved.blob()
        if(!live)return
        setSource(data?blob=URL.createObjectURL(data):url(b.id,'audio'))
      }
    }
    start().catch(e=>fail(message(e)))
    return ()=>{live=false;if(blob)URL.revokeObjectURL(blob);release(b.id)}
  },[])
  if(!m||error||!m.sentences.length)return <div className="session">
    <header><button onClick={exit}>‹ Library</button></header>
    <p className="notice" role={error?'alert':'status'}>{error||(m?'This book has no readable text.':'Opening '+b.title+'…')}</p>
  </div>
  return <Session {...{b,m,source,books,open,exit}}/>
}
function Session({b,m,source,books,open,exit}:Omit<Props,'book'>&{b:Book;m:Manifest;source:string}){
  const audio=useRef<HTMLAudioElement>(null),text=useRef<HTMLDivElement>(null)
  const [p]=useState(()=>position(b)),ready=b.status==='READY'
  const [listening,listen]=useState(ready&&p?.last_mode!=='reading')
  const [sid,setID]=useState(Math.min(p?.sentence_id||0,m.sentences.length-1))
  const [ms,time]=useState(()=>p?offset(m.sentences,p):m.sentences[sid].start_ms)
  const [rate,speed]=useState<number>(()=>read('speed',1)),[sleep,timer]=useState(''),[playing,play]=useState(false)
  const [follow,track]=useState(true),[panel,show]=useState(''),[jump,reset]=useState(0),[error,fail]=useState('')
  const [marks,refresh]=useState(()=>bookmarks(b.id)),[offer,suggest]=useState<Change>()
  const last=useRef(ms),seen=useRef(p?.event_id)
  const chapter=m.sentences[sid].chapter_index,c=m.chapters[chapter]
  const flush=()=>sync().catch(()=>{})
  function record(i:number,t:number,mode:string,mark?:Partial<Change>){
    const e:Change={event_id:crypto.randomUUID(),kind:mark?'bookmark':'progress',book_id:b.id,updated_at:new Date().toISOString(),device_name:'web',client_seq:Date.now(),chapter_index:m.sentences[i].chapter_index,sentence_id:i,audio_offset_ms:Math.round(t),last_mode:mode,...mark}
    write(e);
    if(!mark)seen.current=e.event_id
  }
  function seek(t:number,i=active(m.sentences,t),manual=true){
    const v=Math.max(0,Math.min(t,m.duration_ms))
    time(v);
    setID(i);
    last.current=v
    if(audio.current&&manual)audio.current.currentTime=v/1000
    if(manual){track(true);reset(x=>x+1);show('')}
    record(i,v,listening?'listening':'reading')
  }
  function go(i:number,manual=true){seek(m.sentences[i].start_ms,i,manual)}
  useEffect(()=>{
    const id=setInterval(()=>{
      const remote=position(b)
      if(remote&&remote.event_id!==seen.current&&remote.device_name!=='web'){
        seen.current=remote.event_id
        if(remote.chapter_index!==chapter||Math.abs(remote.audio_offset_ms-last.current)>120000)suggest(remote)
      }
    },3000)
    window.addEventListener('pagehide',flush)
    return ()=>{
      clearInterval(id);
      window.removeEventListener('pagehide',flush);
      flush()
    }
  },[chapter])
  useEffect(()=>{
    if(!sleep||sleep==='end')return
    const id=setTimeout(()=>{audio.current?.pause();timer('')},Number(sleep)*60000)
    return ()=>clearTimeout(id)
  },[sleep])
  useEffect(()=>{
    if(!playing)return
    const id=setInterval(()=>{
      const a=audio.current;
      if(!a)return
      const t=Math.min(m.duration_ms,Math.round(a.currentTime*1000))
      if(t===last.current)return
      if(sleep==='end'&&t>=c.end_ms){a.pause();timer('');seek(c.end_ms);return}
      const next=active(m.sentences,t)
      if(next!==sid||Math.abs(t-last.current)>=1000){last.current=t;record(next,t,'listening')}
      time(t);
      setID(next)
    },100)
    return ()=>clearInterval(id)
  },[playing,sid,sleep])
  useEffect(()=>{
    if(listening&&follow)document.getElementById('line'+sid)?.scrollIntoView({block:'center',behavior:'smooth'})
  },[sid,follow,listening])
  function toggle(){
    const a=audio.current;
    if(!a)return
    if(a.paused)a.play().catch(()=>fail('Playback failed. Check the download or connection.'));else a.pause()
  }
  function mode(value:boolean){
    show('')
    if(value===listening)return
    if(audio.current){capture(audio.current);audio.current.pause()}
    listen(value);
    track(true)
    flush()
    if(value&&audio.current)audio.current.currentTime=ms/1000
  }
  // Saves the playhead after playback that the 100 ms sampler has not recorded yet.
  function capture(a:HTMLAudioElement){
    if(a.paused&&!playing)return
    const t=Math.min(m.duration_ms,Math.round(a.currentTime*1000))
    if(Math.abs(t-last.current)<250)return
    const i=active(m.sentences,t)
    last.current=t;
    time(t);
    setID(i);
    record(i,t,'listening')
  }
  function paused(a:HTMLAudioElement){
    capture(a)
    play(false)
    flush()
  }
  useEffect(()=>{refresh(bookmarks(b.id))},[books,panel])
  const mark=marks.find(x=>x.sentence_id===sid)
  function bookmark(old?:Change){
    const i=old?.sentence_id??sid
    record(i,old?.audio_offset_ms??ms,listening?'listening':'reading',{id:old?.id||crypto.randomUUID(),label:m.sentences[i].text.slice(0,100),deleted_at:old?new Date().toISOString():undefined})
    refresh(bookmarks(b.id));
    flush()
  }
  const groups=new Map<number,typeof m.sentences>()
  for(let i=c.sentence_start;i<(m.chapters[chapter+1]?.sentence_start??m.sentences.length);i++){
    const line=m.sentences[i]
    if(!groups.has(line.paragraph_index))groups.set(line.paragraph_index,[])
    groups.get(line.paragraph_index)!.push(line)
  }
  return <div className="session">
    <header>
      <button onClick={exit}>‹ Library</button>
      <nav>
        <button disabled={!ready} aria-pressed={listening} onClick={()=>mode(true)}>Listening</button>
        <button aria-pressed={!listening} onClick={()=>mode(false)}>Reading</button>
      </nav>
      <div className="row">
        <button aria-label="Bookmark" aria-pressed={!!mark} onClick={()=>bookmark(mark)}>⚑</button>
        <button aria-label="Contents" onClick={()=>show('Chapters')}>☰</button>
      </div>
    </header>
    <div className="caption">
      <button onClick={()=>show('Books')}>{b.title}</button>{' · '}
      <button onClick={()=>show('Chapters')}>{c.title}</button>{' · '}
      {Math.round(100*sid/m.sentences.length)}%
    </div>
    {/* Reading fetches no audio. Listening loads the header, then plays and seeks with range requests. */}
    {source&&<audio src={source} ref={audio} preload={listening?'metadata':'none'} onLoadedMetadata={e=>{
      e.currentTarget.currentTime=ms/1000;
      e.currentTarget.playbackRate=rate
    }} onPlay={()=>play(true)} onPause={e=>paused(e.currentTarget)} onEnded={()=>{play(false);seek(m.duration_ms)}} onError={()=>fail('Audio unavailable')}/>}
    {offer&&<div className="offer" role="status">
      <button className="accent" onClick={()=>{
          seek(offset(m.sentences,offer),offer.sentence_id);
          suggest(undefined)
        }}>Resume from {offer.device_name} at {m.chapters[offer.chapter_index]?.title||clock(offset(m.sentences,offer))}</button>
      <button aria-label="Dismiss" onClick={()=>suggest(undefined)}>×</button>
    </div>}
    {error&&<p className="notice" role="alert">{error}</p>}
    {listening?<>
      <div className="transcript" ref={text} onWheel={()=>track(false)} onTouchMove={()=>track(false)}>
        {Array.from(groups,([n,lines])=><p key={n}>
          {lines.map(s=><React.Fragment key={s.id}>
            <span id={'line'+s.id} role="button" tabIndex={0} className={sid===s.id?'spoken':undefined} aria-current={sid===s.id||undefined}
              onClick={()=>go(s.id)} onKeyDown={e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();go(s.id)}}}>{s.text}</span>
            {' '}
          </React.Fragment>)}
        </p>)}
      </div>
      {!follow&&<button className="jump" onClick={()=>track(true)}>Jump to playing</button>}
      <footer>
        <input aria-label="Position" type="range" min="0" max={m.duration_ms} value={ms} onChange={e=>seek(+e.target.value)}/>
        <div className="between"><small>{clock(ms)}</small><small>−{clock(m.duration_ms-ms)}</small></div>
        <div className="between">
          <select aria-label="Playback speed" value={rate} onChange={e=>{
              const v=+e.target.value;
              speed(v);
              save('speed',v);
              if(audio.current)audio.current.playbackRate=v
            }}>
            {[.75,1,1.25,1.5,1.75,2,2.5,3].map(v=><option key={v} value={v}>{v}×</option>)}
          </select>
          <div className="row">
            <button onClick={()=>seek(ms-15000)}>−15</button>
            <button disabled={!source} className="play accent" onClick={toggle}>{playing?'Ⅱ':'▶'}</button>
            <button onClick={()=>seek(ms+15000)}>+15</button>
          </div>
          <select aria-label="Sleep timer" value={sleep} onChange={e=>timer(e.target.value)}>
            <option value="">☾ Off</option>
            {[15,30,45,60].map(v=><option key={v} value={v}>{v}m</option>)}
            <option value="end">Ch. end</option>
          </select>
        </div>
      </footer>
    </>:
    <Reader key={jump} {...{b,m,sid}} move={i=>{if(i!==sid)go(i,false)}}/>}
    {panel&&<div className="overlay" onClick={()=>show('')}>
      <aside onClick={e=>e.stopPropagation()}>
        <nav>
          {['Chapters','Bookmarks','Books'].map(v=><button key={v} aria-pressed={v===panel} onClick={()=>show(v)}>{v}</button>)}
          <button onClick={()=>show('')}>×</button>
        </nav>
        {panel==='Chapters'?m.chapters.map((ch,i)=><button key={i} className="entry" aria-pressed={i===chapter} onClick={()=>go(ch.sentence_start)}>
          {ch.title}
        </button>):
        panel==='Books'?books.filter(x=>x.readable).map(x=><button className="entry" key={x.id} aria-pressed={x.id===b.id} onClick={()=>{show('');open(x)}}>
          {x.title}<small>{x.author||'Unknown author'}</small>
        </button>):
        marks.length?marks.map(x=><div className="mark" key={x.id}>
          <button className="entry" onClick={()=>seek(offset(m.sentences,x),x.sentence_id)}>
            {x.label}<small>{m.chapters[m.sentences[x.sentence_id]?.chapter_index]?.title}</small>
          </button>
          <button aria-label={'Remove bookmark '+x.label} onClick={()=>bookmark(x)}>×</button>
        </div>):<p>No bookmarks yet.</p>}
      </aside>
    </div>}
  </div>
}
