self.addEventListener('install',e=>e.waitUntil(caches.open(version).then(cache=>cache.addAll(files))))
self.addEventListener('activate',e=>e.waitUntil(caches.keys().then(keys=>Promise.all(keys.filter(k=>k.startsWith('shell-')&&k!==version).map(k=>caches.delete(k))))))
self.addEventListener('fetch',e=>{
 const url=new URL(e.request.url)
 if(url.origin===location.origin && files.includes(url.pathname) && e.request.method==='GET')
   e.respondWith(caches.open(version).then(async cache=>await cache.match(url.pathname) || fetch(e.request)))
})
