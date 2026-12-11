import React,{useEffect,useRef,useState} from 'react'
import {asset,read,save} from './api'
import type {Book,Manifest} from './model'

type Props={b:Book;m:Manifest;sid:number;move:(i:number)=>void}
const themes={Sepia:['#f5ecd9','#30261b'],Light:['#fff','#24211d'],Dark:['#201e1b','#eee6d8'],OLED:['#000','#eee']}
const defaults={theme:'Sepia' as keyof typeof themes,font:'Georgia',size:20,margin:6,scroll:true}
export default function Reader(props:Props){
  const {b,m,sid,move}=props
  const [prefs,update]=useState(()=>read('reader',defaults)),[flow,reflow]=useState(false)
  function change(x:Partial<typeof prefs>){const next={...prefs,...x};save('reader',next);update(next)}
  const [background,color]=themes[prefs.theme]
  const style={background,color,fontFamily:prefs.font,fontSize:prefs.size,paddingInline:prefs.margin+'%'}
  return <>
    <div className="tools">
      {b.format==='pdf'&&<button onClick={()=>reflow(!flow)}>{flow?'Original PDF':'Reflow text'}</button>}
      <select aria-label="Theme" value={prefs.theme} onChange={e=>change({theme:e.target.value as keyof typeof themes})}>
        {Object.keys(themes).map(v=><option key={v}>{v}</option>)}
      </select>
      <select aria-label="Font" value={prefs.font} onChange={e=>change({font:e.target.value})}>
        {['Georgia','Arial','serif','monospace'].map(v=><option key={v}>{v}</option>)}
      </select>
      <button onClick={()=>change({size:Math.max(12,prefs.size-2)})}>A−</button>
      <button onClick={()=>change({size:Math.min(42,prefs.size+2)})}>A+</button>
      <input aria-label="Margins" type="range" min={0} max={22} value={prefs.margin} onChange={e=>change({margin:+e.target.value})}/>
      {b.format==='epub'&&<button onClick={()=>change({scroll:!prefs.scroll})}>{prefs.scroll?'Scroll':'Pages'}</button>}
    </div>
    <div className="reader" style={style}>
      {b.format==='epub'?<Epub key={JSON.stringify(prefs)} {...props} {...{prefs,background,color}}/>:
      b.format==='pdf'&&!flow?<PDF {...props}/>:<Text {...{b,m,sid,move,flow}}/>}
    </div>
  </>
}
function Text({b,m,sid,move,flow}:Props&{flow:boolean}){
  const ref=useRef<HTMLDivElement>(null),[body,set]=useState(''),manual=useRef(false)
  useEffect(()=>{
    if(!flow)asset(b.id,'rendered').then(r=>r.text()).then(set).catch(()=>set('Could not load text.'))
  },[])
  useEffect(()=>{
    ref.current?.querySelector('#s'+sid)?.scrollIntoView({block:'center'})
  },[body,flow])
  function scroll(){
    const box=ref.current!
    if(!manual.current)return
    const rect=box.getBoundingClientRect()
    for(const line of box.querySelectorAll<HTMLElement>('[data-sid]')){
      if(line.getBoundingClientRect().bottom>rect.top+15){move(Number(line.dataset.sid!.slice(1)));break}
    }
  }
  return <div className="paper" ref={ref} onWheel={()=>manual.current=true} onTouchMove={()=>manual.current=true} onPointerDown={()=>manual.current=true} onKeyDown={()=>manual.current=true} tabIndex={0} onScroll={scroll} onClick={e=>{
      const id=(e.target as HTMLElement).closest<HTMLElement>('[data-sid]')?.dataset.sid
      if(id)move(+id.slice(1))
    }}>
    {flow?m.sentences.map(s=><React.Fragment key={s.id}>
      <span data-sid={'s'+s.id} id={'s'+s.id}>{s.text}</span>
      {s.paragraph_index!==m.sentences[s.id+1]?.paragraph_index?<br/>:' '}
    </React.Fragment>):<div dangerouslySetInnerHTML={{__html:body}}/>}
  </div>
}
function PDF({b,m,sid,move}:Props){
  const [outline,setOutline]=useState<{title:string;page:number}[]>([])
  const canvas=useRef<HTMLCanvasElement>(null),[pdf,open]=useState<any>(),[err,fail]=useState('')
  const anchor=m.sentences[sid].anchor.pdf!,[page,setPage]=useState(anchor.page_number),[zoom,set]=useState(100)
  useEffect(()=>{
    let task:any,live=true
    async function init(){
      const lib=await import('pdfjs-dist')
      lib.GlobalWorkerOptions.workerSrc=(await import('pdfjs-dist/build/pdf.worker.min.mjs?url')).default
      const data=await (await asset(b.id,'source')).arrayBuffer()
      if(!live)return
      task=lib.getDocument({data,isEvalSupported:false})
      const doc=await task.promise
      open(doc)
      const entries=await doc.getOutline() || []
      const toc=[]
      for(const entry of entries){
        const dest=typeof entry.dest==='string'?await doc.getDestination(entry.dest):entry.dest
        if(dest?.[0]!=null){
          const index=typeof dest[0]==='number'?dest[0]:await doc.getPageIndex(dest[0])
          toc.push({title:entry.title,page:index+1})
        }
      }
      if(live)setOutline(toc)
    }
    init().catch(e=>fail(String(e)))
    return ()=>{live=false;task?.destroy()}
  },[])
  useEffect(()=>{
    if(!pdf)return
    let job:any,live=true
    pdf.getPage(page).then((p:any)=>{
      if(!live)return
      const el=canvas.current!,viewport=p.getViewport({scale:2})
      el.width=viewport.width;
      el.height=viewport.height
      job=p.render({canvas:el,canvasContext:el.getContext('2d'),viewport})
      return job.promise
    }).catch((e:Error)=>{if(live)fail(String(e))})
    return ()=>{live=false;job?.cancel()}
  },[page,pdf])
  function go(n:number){
    setPage(n)
    const line=m.sentences.find(s=>s.anchor.pdf!.page_number>=n)
    if(line)move(line.id)
  }
  const [x,y,right,bottom]=anchor.bbox
  return <>
    {err}
    <div className="paper">
      <div style={{position:'relative',width:zoom+'%'}}>
        <canvas ref={canvas} style={{width:'100%',display:'block'}}/>
        {anchor.page_number===page&&<div className="flash" key={page} style={{left:x*100+'%',top:y*100+'%',width:(right-x)*100+'%',height:(bottom-y)*100+'%'}}/>}
      </div>
    </div>
    {pdf&&<div className="tools">
      {outline.length>0&&<select aria-label="PDF outline" value="" onChange={e=>go(+e.target.value)}>
        <option value="" disabled>Outline</option>
        {outline.map((x,i)=><option key={i} value={x.page}>{x.title}</option>)}
      </select>}
      <button disabled={page<=1} onClick={()=>go(page-1)}>‹</button>
      <input aria-label="Page" type="range" min="1" max={pdf.numPages} value={page} onChange={e=>go(+e.target.value)}/>
      <span>{page} / {pdf.numPages}</span>
      <button disabled={page>=pdf.numPages} onClick={()=>go(page+1)}>›</button>
      <button onClick={()=>set(zoom>=250?100:zoom+50)}>{zoom}%</button>
    </div>}
  </>
}
function Epub({b,m,sid,move,prefs,background,color}:Props&{prefs:typeof defaults;background:string;color:string}){
  const touched=useRef(false)
  const el=useRef<HTMLDivElement>(null),view=useRef<any>(),[error,fail]=useState('')
  useEffect(()=>{
    let book:any,live=true
    const interacted=()=>{touched.current=true}
    const root=el.current!
    for(const event of ['wheel','touchmove','pointerdown','keydown'])root.addEventListener(event,interacted)
    async function init(){
      const epub=(await import('epubjs')).default
      const data=await (await asset(b.id,'source')).arrayBuffer()
      if(!live)return
      book=epub(data)
      await book.ready
      if(!live)return
      const r=view.current=book.renderTo(el.current!,{width:'100%',height:'100%',flow:prefs.scroll?'scrolled-doc':'paginated',spread:'none',allowScriptedContent:false})
      r.themes.default({body:{background:background+' !important',color:color+' !important'}})
      r.themes.font(prefs.font);
      r.themes.fontSize(prefs.size+'px')
      const a=m.sentences[sid].anchor.epub!
      const match=(href:string,path:string)=>decodeURIComponent(path.split('#')[0]).endsWith(decodeURIComponent(href.split('#')[0]).replace(/^\.\//,''))
      const section=book.spine.spineItems.find((s:any)=>match(s.href,a.href))
      r.on('relocated',(loc:any)=>{
        if(!touched.current||!live)return
        const pos=loc.start
        const lines=m.sentences.filter(s=>match(pos.href,s.anchor.epub!.href))
        if(!lines.length)return
        const target=(pos.displayed.page-1)/Math.max(1,pos.displayed.total)
        const nearest=lines.reduce((x,y)=>Math.abs(x.anchor.epub!.progression-target)<Math.abs(y.anchor.epub!.progression-target)?x:y)
        move(nearest.id)
      })
      await r.display(section?.href)
      if(!live)return
      const contents=r.getContents()[0]
      if(contents){
        const doc=contents.document as Document
        const walker=doc.createTreeWalker(doc.body,NodeFilter.SHOW_TEXT)
        let node:Node|null
        while((node=walker.nextNode())){
          const idx=node.textContent?.indexOf(a.quote.exact)??-1
          if(idx>=0){
            const range=doc.createRange();
            range.setStart(node,idx);
            range.collapse(true);
            await r.display(contents.cfiFromRange(range));
            break
          }
        }
      }
      if(!live)return
      r.on('rendered',()=>{if(live)attach()})
      function attach(){
        for(const frame of r.getContents()){
          for(const event of ['wheel','touchmove','pointerdown','keydown']){
            frame.document.addEventListener(event,interacted,{once:true})
          }
        }
      }
      attach()
    }
    init().catch(e=>fail(String(e)))
    return ()=>{
      live=false
      for(const event of ['wheel','touchmove','pointerdown','keydown'])root.removeEventListener(event,interacted)
      book?.destroy()
    }
  },[])
  return <>
    {error}
    <div style={{flex:1,minHeight:0}} ref={el}/>
    <div className="tools">
      <button onClick={()=>{touched.current=true;view.current?.prev()}}>‹ Previous</button>
      <button onClick={()=>{touched.current=true;view.current?.next()}}>Next ›</button>
    </div>
  </>
}
