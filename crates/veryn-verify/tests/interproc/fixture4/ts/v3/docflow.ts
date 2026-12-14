import {requirePublisher} from './auth'; import {publish} from './store';
async function B(u, w) { }
async function C(u, w) { await run(u, w); }
export async function run(u, w) { await requirePublisher(u, w); await B(u, w); }
