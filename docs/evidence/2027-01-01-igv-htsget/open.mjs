import {createRequire} from 'module'; const r=createRequire(process.cwd()+'/'); const {chromium}=r('playwright-core');
const [,,u,out,tok]=process.argv;
const b=await chromium.launch({executablePath:process.env.CHROME||'/usr/bin/google-chrome',args:['--no-sandbox']}); const p=await b.newPage({viewport:{width:1200,height:620}});
p.on('console',m=>{if(['error','warning'].includes(m.type()))console.log('console:',m.text().slice(0,260))}); p.on('response',x=>{if(x.url().includes('18080')||x.url().includes('/f/'))console.log(x.status(),x.request().method(),x.url().slice(0,130))});
await p.goto('http://127.0.0.1:18090/page.html?u='+encodeURIComponent(u)+(tok?'&tok='+encodeURIComponent(tok):'')); await p.waitForFunction('window.done',{timeout:60000}); await p.waitForTimeout(3000);
console.log('err',await p.evaluate('window.err'));
console.log('reads', await p.evaluate(`(async()=>{const t=b.trackViews.find(v=>v.track.type==='alignment').track;const c=await t.featureSource.getAlignments('NC_045512.2',10000,10100);let n=0;for(const g of (c.packedGroups?[...c.packedGroups.values()]:[]))for(const r of g.rows)n+=r.alignments.length;const k=c.coverageMap.coverage[10028-c.coverageMap.bpStart];return JSON.stringify({n,cov10029:k&&k.total,A:k.posA+k.negA,C:k.posC+k.negC,G:k.posG+k.negG,T:k.posT+k.negT})})()`).catch(e=>String(e).slice(0,300)));
await p.screenshot({path:out}); await b.close();
