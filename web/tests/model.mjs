import {test} from 'node:test'
import assert from 'node:assert/strict'
import {active,allowance,clock,newer,narration,narrator,offset,providers} from '../src/model.ts'
test('timeline boundaries, including skipped phrases',()=>{
 const lines=[1200,2000,2000,3400].map(start_ms=>({start_ms}))
 assert.deepEqual([0,1199,1999,2000,3399,9999].map(t=>active(lines,t)),[0,0,0,2,2,3])
 assert.equal(clock(3601000),'1:00:01')
})
test('same timestamp tie breaking matches Rust',()=>{
 const a={updated_at:'2026-12-11T01:01:00.000Z',client_seq:1,event_id:'a'}
 const b={...a,event_id:'b'}
 assert.equal(newer(b,a),b)
 assert.equal(newer(b,{...a,client_seq:2}).client_seq,2)
})
test('voice names are sent only with an explicit provider',()=>{
 assert.deepEqual(providers.slice(0,2).map(p=>p.value),['','auto'])
 assert.deepEqual(narration('','en-US-Chirp3-HD-Aoede',false),{})
 assert.deepEqual(narration('auto','en-US-Chirp3-HD-Aoede',false),{provider:'auto'})
 assert.deepEqual(narration('google-chirp3',' en-US-Chirp3-HD-Aoede ',false),{provider:'google-chirp3',voice:'en-US-Chirp3-HD-Aoede'})
 assert.deepEqual(narration('deepinfra-kokoro','',false),{provider:'deepinfra-kokoro'})
 assert.deepEqual(narration('google-chirp3','x',true),{})
})
test('stored offsets outside their sentence fall back to its start',()=>{
 const lines=[0,1000,2000,2000,3000].map((start_ms,id)=>({id,start_ms,end_ms:start_ms+1000}))
 assert.equal(offset(lines,{sentence_id:1,audio_offset_ms:1500}),1500)
 assert.equal(offset(lines,{sentence_id:4,audio_offset_ms:0}),3000)
 assert.equal(offset(lines,{sentence_id:2,audio_offset_ms:2400}),2400)
 assert.equal(offset(lines,{sentence_id:9,audio_offset_ms:0}),3000)
 assert.equal(offset([],{sentence_id:0,audio_offset_ms:5}),0)
})
test('Google allowance is optional and labelled as a local count',()=>{
 assert.equal(allowance(undefined),undefined)
 assert.equal(allowance({}),undefined)
 assert.equal(allowance({google_enabled:false,google_remaining_chars:5}),'Google narration is off on this server.')
 const text=allowance({google_enabled:true,google_limit_chars:1000000,google_reserved_chars:250000,google_remaining_chars:600000})
 assert.match(text,/600K characters left of 1M, 250K reserved/)
 assert.match(text,/conservative local count/)
 assert.match(allowance({google_enabled:true,google_limit_chars:900,google_reserved_chars:1000}),/0 characters left of 900/)
 assert.equal(allowance({google_enabled:true}),undefined)
})
test('book details summarise the provider used and why',()=>{
 assert.equal(narrator({}),undefined)
 assert.equal(narrator({provider:'auto',audio_source:'human'}),'Companion recording')
 assert.equal(narrator({requested_provider:'auto',provider:'google-chirp3',fallback_provider:'deepinfra-orpheus',fallback_from_sentence:3}),
  'Chirp 3 HD · Google, then Orpheus · DeepInfra from sentence 4 (requested Auto)')
 assert.equal(narrator({requested_provider:'auto',provider:'deepinfra-kokoro',provider_reason:'Google allowance exhausted'}),
  'Kokoro · DeepInfra (requested Auto: Google allowance exhausted)')
 assert.equal(narrator({requested_provider:'google-chirp3',provider:'google-chirp3',provider_reason:null}),'Chirp 3 HD · Google')
 assert.equal(narrator({requested_provider:null,provider:'deepinfra-orpheus'}),'Orpheus · DeepInfra (requested Server default)')
 assert.equal(narrator({requested_provider:'auto',provider:null}),'Narration pending (requested Auto)')
 assert.equal(narrator({provider:'future-tts'}),'future-tts')
})
