// Generated, redistributable inputs for both mock and real server tests.
import {crc32} from 'node:zlib'

function wav(ms){
  const n=8*ms,b=Buffer.alloc(44+2*n)
  b.write('RIFF',0);b.writeUInt32LE(36+2*n,4);b.write('WAVEfmt ',8);b.writeUInt32LE(16,16);b.writeUInt16LE(1,20);b.writeUInt16LE(1,22)
  b.writeUInt32LE(8000,24);b.writeUInt32LE(16000,28);b.writeUInt16LE(2,32);b.writeUInt16LE(16,34);b.write('data',36);b.writeUInt32LE(2*n,40)
  return b
}
function pdf(pages,outline=[]){
  const o=['','<< /Type /Catalog /Pages 2 0 R >>','','<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>']
  pages.forEach((text,i)=>{
    const stream=`BT /F1 24 Tf 72 700 Td (${text}) Tj ET`
    o.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents ${5+2*i} 0 R >>`,
      `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`)
  })
  o[2]=`<< /Type /Pages /Kids [${pages.map((_,i)=>4+2*i+' 0 R').join(' ')}] /Count ${pages.length} >>`
  // Optional flat PDF outline entries, ordered [title, one-based page].
  if(outline.length){
    const root=o.length
    o[1]=`<< /Type /Catalog /Pages 2 0 R /Outlines ${root} 0 R >>`
    o.push(`<< /Type /Outlines /First ${root+1} 0 R /Last ${root+outline.length} 0 R /Count ${outline.length} >>`)
    outline.forEach(([title,page],i)=>{
      const prev=i?`/Prev ${root+i} 0 R`:''
      const next=i+1<outline.length?`/Next ${root+i+2} 0 R`:''
      o.push(`<< /Title (${title}) /Parent ${root} 0 R ${prev} ${next} /Dest [${4+2*(page-1)} 0 R /Fit] >>`)
    })
  }
  let out='%PDF-1.4\n'
  const at=[]
  for(let i=1;i<o.length;i++){at.push(out.length);out+=`${i} 0 obj\n${o[i]}\nendobj\n`}
  const xref=out.length
  out+=`xref\n0 ${o.length}\n0000000000 65535 f \n`+at.map(n=>String(n).padStart(10,'0')+' 00000 n \n').join('')
  return Buffer.from(out+`trailer\n<< /Size ${o.length} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`,'latin1')
}
function zip(entries){
  const local=[],central=[]
  let offset=0
  for(const [name,text] of entries){
    const data=Buffer.from(text),n=Buffer.from(name),crc=crc32(data)
    const h=Buffer.alloc(30),c=Buffer.alloc(46)
    h.writeUInt32LE(0x04034b50,0);h.writeUInt16LE(20,4);h.writeUInt32LE(crc,14);h.writeUInt32LE(data.length,18);h.writeUInt32LE(data.length,22);h.writeUInt16LE(n.length,26)
    c.writeUInt32LE(0x02014b50,0);c.writeUInt16LE(20,4);c.writeUInt16LE(20,6);c.writeUInt32LE(crc,16);c.writeUInt32LE(data.length,20);c.writeUInt32LE(data.length,24);c.writeUInt16LE(n.length,28);c.writeUInt32LE(offset,42)
    local.push(h,n,data);central.push(c,n);offset+=30+n.length+data.length
  }
  const dir=Buffer.concat(central),end=Buffer.alloc(22)
  end.writeUInt32LE(0x06054b50,0);end.writeUInt16LE(entries.length,8);end.writeUInt16LE(entries.length,10);end.writeUInt32LE(dir.length,12);end.writeUInt32LE(offset,16)
  return Buffer.concat([...local,dir,end])
}
const xhtml=(title,body)=>`<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>${title}</title></head><body>${body}</body></html>`
// chapters: [title, [paragraph, ...]] in reading order.
function book(title,chapters){
  const items=chapters.map((_,i)=>`<item id="c${i+1}" href="c${i+1}.xhtml" media-type="application/xhtml+xml"/>`).join('')
  return zip([
    ['mimetype','application/epub+zip'],
    ['META-INF/container.xml','<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>'],
    ['OEBPS/content.opf',`<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">synthetic</dc:identifier><dc:title>${title}</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>${items}</manifest><spine>${chapters.map((_,i)=>`<itemref idref="c${i+1}"/>`).join('')}</spine></package>`],
    ['OEBPS/nav.xhtml',xhtml('Contents','<nav epub:type="toc" xmlns:epub="http://www.idpf.org/2007/ops"><ol>'+chapters.map(([t],i)=>`<li><a href="c${i+1}.xhtml">${t}</a></li>`).join('')+'</ol></nav>')],
    ...chapters.map(([t,paras],i)=>[`OEBPS/c${i+1}.xhtml`,xhtml(t,`<h1>${t}</h1>`+paras.map(p=>`<p>${p}</p>`).join(''))])
  ])
}
const epub=book('Lantern Notes',[['Lamps',['The lamp was lit. The wick burned low.']],['Tides',['The tide came in. The <em>boats</em> rose.']]])

export {pdf,epub,book,wav}
