import {defineConfig} from 'vite'
import fs from 'node:fs'
export default defineConfig({
 server:{proxy:{'/api':'http://127.0.0.1:3100'}},
 build:{target:'es2022'},
 plugins:[{name:'offline-shell',generateBundle(_,files){
 const paths=['/',...Object.keys(files).filter(x=>x.startsWith('assets/')).map(x=>'/'+x)]
 this.emitFile({type:'asset',fileName:'sw.js',source:
   'const files='+JSON.stringify(paths)+', version="shell-'+Date.now()+'";\n'+fs.readFileSync('worker.js','utf8')})
 }}]
})
