import {test} from 'node:test'
import assert from 'node:assert/strict'
import {active,clock,newer,narrator,offset,pcCommand} from '../src/model.ts'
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
test('PC CLI command quotes book and optional companion audio',()=>{
 assert.equal(pcCommand(),'cadence push --where pc "<book>"')
 assert.equal(pcCommand('sample.epub'),'cadence push --where pc "sample.epub"')
 assert.equal(pcCommand('My Book.epub','My Book.m4b'),'cadence push --where pc "My Book.epub" --audio "My Book.m4b"')
 assert.equal(pcCommand('  ',' audio.mp3 '),'cadence push --where pc "<book>" --audio "audio.mp3"')
 assert.equal(pcCommand('A "Special" $Book.epub'),'cadence push --where pc "A \\"Special\\" \\$Book.epub"')
})
test('stored offsets outside their sentence fall back to its start',()=>{
 const lines=[0,1000,2000,2000,3000].map((start_ms,id)=>({id,start_ms,end_ms:start_ms+1000}))
 assert.equal(offset(lines,{sentence_id:1,audio_offset_ms:1500}),1500)
 assert.equal(offset(lines,{sentence_id:4,audio_offset_ms:0}),3000)
 assert.equal(offset(lines,{sentence_id:2,audio_offset_ms:2400}),2400)
 assert.equal(offset(lines,{sentence_id:9,audio_offset_ms:0}),3000)
 assert.equal(offset([],{sentence_id:0,audio_offset_ms:5}),0)
})
test('book details summarise self-hosted and legacy narration cleanly',()=>{
 assert.equal(narrator({}),undefined)
 assert.equal(narrator({audio_source:'human'}),'Companion recording (local Whisper)')
 assert.equal(narrator({provider:'auto',audio_source:'human'}),'Companion recording (local Whisper)')
 assert.equal(narrator({provider:'kokoro'}),'Kokoro · Michael (am_michael)')
 assert.equal(narrator({audio_source:'tts:kokoro'}),'Kokoro · Michael (am_michael)')
 assert.equal(narrator({audio_source:'tts:kokoro',provider:'kokoro',voice:'am_michael',requested_provider:null}),'Kokoro · Michael (am_michael)')
 assert.equal(narrator({provider:'kokoro',voice:'af_heart'}),'Kokoro · af_heart')
 assert.equal(narrator({audio_source:'tts:kokoro',voice:' bf_emma '}),'Kokoro · bf_emma')
 assert.equal(narrator({requested_provider:'auto',provider:'google-chirp3',fallback_provider:'deepinfra-orpheus',fallback_from_sentence:3}),
  'Chirp 3 HD · Google, then Orpheus · DeepInfra from sentence 4 (requested Auto)')
 assert.equal(narrator({requested_provider:'auto',provider:'deepinfra-kokoro',provider_reason:'Google allowance exhausted'}),
  'Kokoro · DeepInfra (requested Auto: Google allowance exhausted)')
 assert.equal(narrator({requested_provider:'google-chirp3',provider:'google-chirp3',provider_reason:null}),'Chirp 3 HD · Google')
 assert.equal(narrator({requested_provider:null,provider:'deepinfra-orpheus'}),'Orpheus · DeepInfra (requested Server default)')
 assert.equal(narrator({requested_provider:'auto',provider:null}),'Narration pending (requested Auto)')
 assert.equal(narrator({provider:'future-tts'}),'future-tts')
})
