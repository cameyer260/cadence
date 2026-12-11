import React,{useEffect,useState} from 'react'
import {createRoot} from 'react-dom/client'
import {request,read,save,sync,position,url,upload,prefix,download,offline} from './api'
import {type Book,clock} from './model'
import Player from './Player'
import './style.css'

if('serviceWorker' in navigator && import.meta.env.PROD)navigator.serviceWorker.register('/sw.js').catch(console.warn)
function Cover({book:b}:{book:Book}){
  const [missing,setMissing]=useState('')
  return <div className="cover" style={{'--hue':parseInt(b.id.slice(-4),16)%360} as React.CSSProperties}>
    <small>{b.author||'Cadence'}</small>
    <strong>{b.title}</strong>
    <span>✳</span>
    {missing!==b.updated_at&&<img src={url(b.id,'cover')+'?v='+b.updated_at} alt="" onError={()=>setMissing(b.updated_at)}/>}
  </div>
}
function App(){
  const [books,setBooks]=useState<Book[]>(()=>read('library',[])),[current,open]=useState<Book>()
  const [filter,select]=useState('All'),[q,search]=useState(''),[panel,setPanel]=useState<Book|'add'>()
  const [files,setFiles]=useState<File[]>([]),[busy,setBusy]=useState(''),[error,fail]=useState(''),[online,status]=useState(false)
  const [disk,usage]=useState<{total_bytes:number;free_bytes:number}>()
  async function refresh(){
    try{
      await sync()
      const data:Book[]=await request('books')
      for(const old of read<Book[]>('library',[])){
        if(offline(old.id)&&!data.some(b=>b.id===old.id))await download(old,true)
      }
      setBooks(data);
      save('library',data);
      status(true)
      usage(await request('health'))
    }catch{status(false)}
  }
  useEffect(()=>{
    refresh()
    const stream=new EventSource(prefix+'events')
    let timer=0
    stream.onmessage=()=>{if(!timer)timer=window.setTimeout(()=>{timer=0;refresh()},450)}
    const interval=setInterval(refresh,20000)
    window.addEventListener('online',refresh)
    return ()=>{
      stream.close();
      clearInterval(interval);
      clearTimeout(timer);
      window.removeEventListener('online',refresh)
    }
  },[])
  const selected=panel==='add'?undefined:panel
  const book=files.find(f=>/\.(epub|pdf|txt|md|markdown)$/i.test(f.name))
  const audio=files.find(f=>/\.(mp3|m4a|m4b)$/i.test(f.name))
  function close(){setFiles([]);setPanel(undefined);fail('')}
  async function run(fn:()=>Promise<unknown>){
    setBusy('Working…');
    fail('')
    try{await fn();close();await refresh()}catch(e){fail(String(e))}finally{setBusy('')}
  }
  async function submit(form:FormData){
    const meta=Object.fromEntries(['author','title','provider','voice'].map(k=>[k,String(form.get(k)||'')]))
    if(selected){
      let cover:string|undefined
      const file=files[0]
      if(file){
        const reader=new FileReader()
        cover=await new Promise<string>((resolve,reject)=>{
          reader.onload=()=>resolve(String(reader.result).split(',')[1]);
          reader.onerror=reject;
          reader.readAsDataURL(file)
        })
      }
      await request('books/'+selected.id,'PATCH',{author:meta.author,title:meta.title,cover})
    }else if(book){
      setBusy('Uploading…');
      await upload(book,audio,meta,n=>setBusy(`Uploading ${n}%`))
    }
    else throw Error('Select a book first.')
  }
  const selectedBook=books.find(b=>b.id===current?.id)??current
  if(selectedBook)return <Player key={selectedBook.id+selectedBook.status} book={selectedBook} books={books} open={open} exit={()=>{open(undefined);refresh()}}/>
  const filters=['All','Downloaded','In Progress','In Cloud']
  const visible=books.filter(b=>{
    const p=position(b)
    return (b.title+' '+b.author).toLowerCase().includes(q.toLowerCase())&&
    (filter==='All'||(filter==='Downloaded'&&offline(b.id))||(filter==='In Cloud'&&!offline(b.id))||(filter==='In Progress'&&p&&p.audio_offset_ms<b.duration_ms))
  })
  const resume=books.filter(b=>position(b)&&b.readable).sort((a,b)=>position(b)!.updated_at.localeCompare(position(a)!.updated_at))[0]
  return <main onDragOver={e=>e.preventDefault()} onDrop={e=>{
      e.preventDefault();
      if(!busy&&!selected){setFiles(Array.from(e.dataTransfer.files));setPanel('add')}
    }}>
    <header>
      <b className="logo"><i>◖</i> Cadence</b>
      <div className="row">
        <small>{online?'Synced':'Offline'}</small>
        {disk&&<small className="disk">
          {(disk.free_bytes/1e9).toFixed(1)} GB free
          <meter value={disk.total_bytes-disk.free_bytes} max={disk.total_bytes}/>
        </small>}
        <button className="accent" onClick={()=>setPanel('add')}>＋ Add book</button>
      </div>
    </header>
    <section className="library">
      <div className="between">
        <h1>Library</h1>
        <input type="search" placeholder="Search books" aria-label="Search books" value={q} onChange={e=>search(e.target.value)}/>
      </div>
      <nav>{filters.map(f=><button key={f} aria-pressed={filter===f} onClick={()=>select(f)}>{f}</button>)}</nav>
      {!visible.length&&<button className="empty" onClick={()=>books.length? (search(''),select('All')):setPanel('add')}>
        <b>{books.length?'No matches · Clear filters':'Drop a book here or browse'}</b>
        {!books.length&&<small>EPUB, PDF, Markdown or text · Add an audiobook alongside it if you have one</small>}
      </button>}
      <div className="grid">
        {visible.map(b=>{
          const p=position(b),pct=b.duration_ms?Math.min(100,Math.round(100*(p?.audio_offset_ms||0)/b.duration_ms)):0
          return <article key={b.id}>
            <button className="card" onClick={()=>b.readable?open(b):setPanel(b)}>
              <Cover book={b}/>
              <div className="between">
                <small>{b.format.toUpperCase()}</small>
                <span className="orange">{offline(b.id)?'✓':'☁'}</span>
              </div>
              <b>{b.title}</b>
              <small>{b.author||'Unknown author'}</small>
            </button>
            <div className="between">
              <small>{b.status==='READY'?clock(b.duration_ms)+' · '+pct+'%':b.stage+' '+b.progress_pct+'%'}</small>
              <button aria-label={'Manage '+b.title} onClick={()=>setPanel(b)}>•••</button>
            </div>
            <progress max="100" value={b.status==='READY'?pct:b.progress_pct}/>
          </article>
        })}
      </div>
    </section>
    {resume&&<button className="resume" onClick={()=>open(resume)}>
      <span className="orange">▶</span>
      <b>{resume.title}</b>
      <small>Resume · {clock(position(resume)!.audio_offset_ms)}</small>
    </button>}
    {panel&&<div className="overlay" onClick={()=>!busy&&close()}>
      <form role="dialog" aria-modal="true" onClick={e=>e.stopPropagation()} onSubmit={e=>{
          e.preventDefault();
          const form=new FormData(e.currentTarget);
          run(()=>submit(form))
        }}>
        <div className="between">
          <h2>{selected?'Book details':'Add a book'}</h2>
          <button type="button" disabled={!!busy} onClick={close}>Close</button>
        </div>
        <fieldset disabled={!!busy}>
          {selected?.error&&<p role="alert">
            {selected.error}
            <button type="button" onClick={()=>run(()=>request('jobs/'+selected.id+'/retry','POST'))}>Retry</button>
          </p>}
          <label className="drop">
            {selected?'Replace cover':files.length?files.map(f=>f.name).join(' + '):'Choose or drop a book and optional audiobook'}
            <input type="file" multiple={!selected} accept={selected?'image/png,image/jpeg':'.epub,.pdf,.md,.markdown,.txt,.mp3,.m4a,.m4b'} onChange={e=>setFiles(Array.from(e.target.files||[]))}/>
          </label>
          {!selected&&<>
            <label>Companion audio
              <input type="file" accept=".mp3,.m4b,.m4a" onChange={e=>setFiles([...(book?[book]:[]),...Array.from(e.target.files||[])])}/>
            </label>
            {audio?<small>Align with Groq Whisper</small>:<div className="row">
              <label>Narration
                <select name="provider">
                  <option value="">Server default</option>
                  <option value="deepinfra-kokoro">Kokoro</option>
                  <option value="deepinfra-orpheus">Orpheus</option>
                  <option value="google-chirp3">Chirp 3 HD</option>
                </select>
              </label>
              <label>Voice<input name="voice" placeholder="Default"/></label>
            </div>}
          </>}
          <label>Title
            <input name="title" defaultValue={selected?.title} placeholder={book?.name||'From book'} required={!!selected}/>
          </label>
          <label>Author<input name="author" defaultValue={selected?.author} placeholder="From book"/></label>
          <button className="accent" disabled={!selected&&!book}>
            {busy||(selected?'Save changes':'Add to library')}
          </button>
          {selected&&<div className="between">
            {selected.status==='READY'&&<button type="button" onClick={()=>run(()=>download(selected,offline(selected.id)))}>
              {offline(selected.id)?'Remove download':'Save offline'}
            </button>}
            <button type="button" className="danger" onClick={()=>confirm('Delete '+selected.title+' from your library?')&&run(async()=>{
                await request('books/'+selected.id,'DELETE');
                await download(selected,true)
              })}>Delete book
            </button>
          </div>}
        </fieldset>
        {error&&<p role="alert">{error}</p>}
      </form>
    </div>}
  </main>
}
createRoot(document.getElementById('root')!).render(<App/>)
