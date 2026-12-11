import {test} from 'node:test'
import assert from 'node:assert/strict'
import {active,clock,newer} from '../src/model.ts'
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
