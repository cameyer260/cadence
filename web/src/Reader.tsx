import React,{useEffect,useRef,useState} from 'react'
import {asset,keep,read,save} from './api'
import type {Book,Manifest} from './model'

// Each loader runs once per book session (see keep in api.ts), however often the reader remounts.
const rendered=(b:Book)=>keep(b.id,'rendered',async()=>(await asset(b.id,'rendered')).text())
const source=(b:Book)=>keep(b.id,'source',async()=>(await asset(b.id,'source')).arrayBuffer())
// pdf.js takes ownership of the bytes it parses, so the session keeps the parsed document instead.
const pdfDocument=(b:Book)=>keep(b.id,'pdf',async()=>{
  const lib=await import('pdfjs-dist')
  lib.GlobalWorkerOptions.workerSrc=(await import('pdfjs-dist/build/pdf.worker.min.mjs?url')).default
  const data=await (await asset(b.id,'source')).arrayBuffer()
  return lib.getDocument({data,isEvalSupported:false}).promise
},doc=>doc.destroy())
// Starts loading what the reader will show first.
export function prepare(b:Book){void (b.format==='epub'?source:b.format==='pdf'?pdfDocument:rendered)(b)}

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
    if(!flow)rendered(b).then(set,()=>set('Could not load text.'))
  },[])
  useEffect(()=>{
    // Restore to the top of the view, where scrolling reads the position back, so an open and a small scroll keep the sentence.
    ref.current?.querySelector('#s'+sid)?.scrollIntoView({block:'start'})
  },[body,flow])
  function scroll(){
    const box=ref.current!
    if(!manual.current)return
    // The position is the sentence on the first line below the scroll padding. A sentence that only ends on that line
    // yields to the one that starts there, which matches where an open places the sentence.
    const edge=box.getBoundingClientRect().top+(parseFloat(getComputedStyle(box).scrollPaddingTop)||0)
    const lines=[...box.querySelectorAll<HTMLElement>('[data-sid]')]
    const i=lines.findIndex(line=>line.getBoundingClientRect().bottom>edge)
    if(i<0)return
    const rects=lines[i].getClientRects(),end=rects[rects.length-1],next=lines[i+1]?.getClientRects()[0]
    const tail=end&&(rects.length<2||rects[rects.length-2].bottom<=edge)&&next&&Math.abs(next.top-end.top)<2
    move(Number(lines[tail?i+1:i].dataset.sid!.slice(1)))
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
    let live=true
    async function init(){
      const doc=await pdfDocument(b)
      if(!live)return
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
    init().catch(e=>{if(live)fail(String(e))})
    return ()=>{live=false}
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
      const data=await source(b)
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
      // A static EPUB section can produce many scroll notifications. Index each frame once.
      const indexes=new WeakMap<Document,ReturnType<typeof flatten>>()
      function index(doc:Document){
        let result=indexes.get(doc)
        if(!result){result=flatten(doc);indexes.set(doc,result)}
        return result
      }
      r.on('relocated',(loc:any)=>{
        if(!touched.current||!live)return
        const pos=loc.start
        const lines=m.sentences.filter(s=>match(pos.href,s.anchor.epub!.href))
        if(!lines.length)return
        const exact=visible(lines,pos)
        if(exact)return move(exact.id)
        const target=(pos.displayed.page-1)/Math.max(1,pos.displayed.total)
        const nearest=lines.reduce((x,y)=>Math.abs(x.anchor.epub!.progression-target)<Math.abs(y.anchor.epub!.progression-target)?x:y)
        move(nearest.id)
      })
      // The sentence at the start of the view: the last matched sentence that starts at or before the visible start CFI.
      // Quotes that cannot be found are skipped, so differing text before the view cannot pass for the current sentence.
      function visible(lines:typeof m.sentences,pos:any){
        try{
          const contents=r.getContents().find((c:any)=>c.sectionIndex===pos.index)??r.getContents()[0]
          const start:Range|undefined=contents?.range(pos.cfi)
          if(!start)return
          const flat=index(contents.document)
          let lo=0,hi=flat.at.length
          while(lo<hi){const mid=(lo+hi)>>1;if(start.comparePoint(...flat.at[mid])<0)lo=mid+1;else hi=mid}
          let cursor=0,current:typeof lines[number]|undefined
          for(const line of lines){
            const quote=norm(line.anchor.epub!.quote.exact),found=flat.text.indexOf(quote,cursor)
            if(!quote||found<0)continue
            if(found>lo)break
            current=line
            cursor=found+quote.length
          }
          return current??lines[0]
        }catch{return}
      }
      await r.display(section?.href)
      if(!live)return
      const contents=r.getContents()[0]
      if(contents){
        const flat=index(contents.document),at=locate(flat,a)
        if(at!=null){
          const [node,offset]=flat.at[at],range=(contents.document as Document).createRange()
          range.setStart(node,offset)
          range.collapse(true)
          await r.display(contents.cfiFromRange(range))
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
    const opening=init().catch(e=>{if(live)fail(String(e))})
    return ()=>{
      live=false
      for(const event of ['wheel','touchmove','pointerdown','keydown'])root.removeEventListener(event,interacted)
      // The epub.js startup queue still reads book.package during rapid font or layout changes.
      void opening.then(()=>book?.destroy())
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
const norm=(text:string)=>text.replace(/\s+/g,' ').trim()
const skipped=new Set(['script','style','svg','rt','rp','template','head'])
const blocks=new Set(['p','div','h1','h2','h3','h4','h5','h6','li','blockquote','pre','td','th','tr','dt','dd','figcaption','section','article','aside','header','footer','nav','table','ul','ol','dl','figure','hr'])
// Section text as the server extracts it: noterefs dropped, scripts, styles, SVG, ruby annotations and templates ignored,
// br and block boundaries as spaces, adjacent inline nodes joined without spaces and whitespace collapsed.
// at[i] is the DOM point of text[i].
function flatten(doc:Document){
  let text=''
  const at:[Node,number][]=[]
  const space=(node:Node,offset:number)=>{if(text&&!text.endsWith(' ')){text+=' ';at.push([node,offset])}}
  function walk(node:Node){
    if(node.nodeType===Node.TEXT_NODE){
      const value=node.nodeValue||''
      for(let i=0;i<value.length;i++){
        if(/\s/.test(value[i]))space(node,i)
        else{text+=value[i];at.push([node,i])}
      }
      return
    }
    if(node.nodeType!==Node.ELEMENT_NODE)return
    const el=node as Element,name=el.localName.toLowerCase()
    if(skipped.has(name))return
    const type=el.getAttributeNS('http://www.idpf.org/2007/ops','type')??el.getAttribute('epub:type')
    if(type?.split(/\s+/).includes('noteref'))return
    if(name==='br'||blocks.has(name))space(el,0)
    for(const child of Array.from(el.childNodes))walk(child)
    if(blocks.has(name))space(el,el.childNodes.length)
  }
  walk(doc.body)
  return {text,at}
}
// The opening point for a sentence: the occurrence of its quote that best matches the saved prefix and suffix,
// then the one nearest its progression. Undefined when the quote is absent from the section.
function locate(flat:{text:string},a:{progression:number;quote:{exact:string;prefix:string;suffix:string}}){
  const exact=norm(a.quote.exact),prefix=norm(a.quote.prefix),suffix=norm(a.quote.suffix)
  if(!exact)return
  let best:number|undefined,score=-1,distance=Infinity
  for(let i=flat.text.indexOf(exact);i>=0;i=flat.text.indexOf(exact,i+1)){
    const before=flat.text.slice(0,i).trimEnd(),after=flat.text.slice(i+exact.length).trimStart()
    let n=0
    while(n<prefix.length&&before[before.length-1-n]===prefix[prefix.length-1-n])n++
    let k=0
    while(k<suffix.length&&after[k]===suffix[k])k++
    const d=Math.abs(i/Math.max(1,flat.text.length)-a.progression)
    if(n+k>score||(n+k===score&&d<distance)){best=i;score=n+k;distance=d}
  }
  return best
}
