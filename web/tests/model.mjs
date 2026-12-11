import {test} from 'node:test'
import assert from 'node:assert/strict'
import {active,clock,newer,narration,offset,providers} from '../src/model.ts'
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
