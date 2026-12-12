self.addEventListener('install',e=>e.waitUntil(caches.open(version).then(cache=>cache.addAll(files))))
self.addEventListener('activate',e=>e.waitUntil(caches.keys().then(keys=>Promise.all(keys.filter(k=>k.startsWith('shell-')&&k!==version).map(k=>caches.delete(k))))))
const shell=fallback=>caches.open(version).then(cache=>cache.match('/')).then(r=>r||fallback||Response.error())
self.addEventListener('fetch',e=>{
 const url=new URL(e.request.url)
 if(url.origin!==location.origin || e.request.method!=='GET')return
 if(e.request.mode==='navigate'){
   // Network first, so Cloudflare Access can redirect to sign-in after a session expires. The cached shell covers offline starts.
   const late=new Promise((_,reject)=>setTimeout(reject,5000))
   e.respondWith(Promise.race([fetch(e.request),late]).then(r=>r.ok||r.type==='opaqueredirect'?r:shell(r),()=>shell()))
 }
 else if(files.includes(url.pathname))
   e.respondWith(caches.open(version).then(async cache=>await cache.match(url.pathname) || fetch(e.request)))
 else if(/^\/api\/v1\/books\/[0-9a-f]+\/cover$/.test(url.pathname))
   // Saved books keep their artwork. See download in src/api.ts.
   e.respondWith(fetch(e.request).catch(()=>caches.match(url.pathname,{ignoreSearch:true}).then(r=>r||Response.error())))
})
