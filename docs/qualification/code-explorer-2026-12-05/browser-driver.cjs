const fs = require('fs');
const path = require('path');
const { chromium } = require('/Users/themoretheless/.codex/tmp/osv-periodic-basis-stage-20261008/tools/browser-qualification/node_modules/playwright');
const root = fs.readFileSync('/tmp/rag-code-explorer-root-20261205.txt','utf8').trim();
const out = '/Users/themoretheless/Documents/Sources/rag/docs/qualification/code-explorer-2026-12-05';
fs.mkdirSync(out,{recursive:true});
(async()=>{
  const browser=await chromium.launch({executablePath:'/Applications/Google Chrome Dev.app/Contents/MacOS/Google Chrome Dev',headless:true,timeout:180000});
  const page=await browser.newPage({viewport:{width:1440,height:1100}});
  const errors=[];page.on('pageerror',error=>errors.push(String(error)));
  const checked=[];
  try {
    await page.goto('http://127.0.0.1:17473/code',{waitUntil:'networkidle',timeout:180000});
    await page.getByRole('button',{name:'Открыть charge',exact:true}).waitFor({timeout:180000});checked.push('native map nodes rendered');
    const clipped = await page.locator('svg[aria-label="Граф статических связей"]').evaluate(svg => {
      const bodies = [...svg.querySelectorAll('g[role="button"]')].map(g => ({x:g.transform.baseVal.getItem(0).matrix.e,y:g.transform.baseVal.getItem(0).matrix.f}));
      const edges = [...svg.querySelectorAll('path.code-edge')];
      return edges.length > 0 && edges.every(edge => {
        const end=edge.getPointAtLength(edge.getTotalLength());
        return bodies.every(body => Math.abs(end.x-body.x)>103 || Math.abs(end.y-body.y)>21);
      });
    });
    if (!clipped) throw new Error('Directed arrow terminates inside a node body');
    checked.push('directed arrows terminate outside node bodies');
    await page.screenshot({path:path.join(out,'map-overview.png'),fullPage:true});
    await page.getByRole('button',{name:'Открыть charge',exact:true}).click();
    await page.locator('#code-source code').filter({hasText:'fn charge'}).waitFor({timeout:120000});checked.push('captured source rendered');
    await page.getByRole('button',{name:'Что зависит от символа',exact:true}).click();
    await page.getByRole('region',{name:'Влияние символа'}).getByText(/checkout/).first().waitFor({timeout:120000});checked.push('incoming impact caller rendered');
    await page.getByRole('button',{name:'Открыть checkout',exact:true}).click();
    await page.locator('#code-source code').filter({hasText:'pub fn checkout'}).waitFor({timeout:120000});
    await page.getByRole('textbox',{name:'Целевой символ',exact:true}).fill('validate');
    await page.getByRole('button',{name:'Найти путь',exact:true}).click();
    await page.getByRole('region',{name:'Пути между символами'}).getByRole('button',{name:'validate',exact:true}).waitFor({timeout:120000});checked.push('cross-file static path rendered');
    await page.screenshot({path:path.join(out,'source-path.png'),fullPage:true});
    await page.getByRole('textbox',{name:'Git-репозиторий',exact:true}).fill(root);
    await page.getByRole('button',{name:'Исследовать изменения',exact:true}).click();
    await page.getByRole('region',{name:'Исследование Git diff'}).getByText(/Изменён текст сигнатуры/).first().waitFor({timeout:120000});checked.push('native Git API signature change rendered');
    await page.getByRole('region',{name:'Влияние и тесты: После'}).getByText('tests::checkout_test',{exact:true}).waitFor({timeout:120000});checked.push('native Git related test rendered');
    await page.getByRole('region',{name:'Влияние и тесты: После'}).getByText('Более широкий запуск',{exact:true}).waitFor();checked.push('broader test fallback rendered');
    await page.getByRole('region',{name:'Исследование Git diff'}).getByText(/Изменён текст сигнатуры/).first().evaluate(element => element.scrollIntoView({block:'start'}));
    const layout=await page.getByRole('region',{name:'Исследование Git diff'}).evaluate(element => { const outer=element.getBoundingClientRect(); return [...element.querySelectorAll('.sides > section')].map(pane => { const rect=pane.getBoundingClientRect();return {left:rect.left,right:rect.right,outer_left:outer.left,outer_right:outer.right} }) });
    if(layout.some(pane=>pane.left<pane.outer_left-1||pane.right>pane.outer_right+1))throw new Error('Git columns overflow: '+JSON.stringify(layout));
    checked.push('long argv stays inside responsive before/after columns');
    await page.screenshot({path:path.join(out,'git-api-change.png'),fullPage:true});
    const afterRegion=page.getByRole('region',{name:'Влияние и тесты: После'});
    await afterRegion.locator('summary').filter({hasText:/checkout.*глубина/}).first().click();
    await afterRegion.evaluate(element => element.scrollIntoView({block:'start'}));
    await page.screenshot({path:path.join(out,'git-investigation.png'),fullPage:true});
    if(errors.length)throw new Error(errors.join('\n'));
    fs.writeFileSync(path.join(out,'browser-checks.json'),JSON.stringify({status:'passed',url:'http://127.0.0.1:17473/code',fixture_root:root,own_database:true,production_database_used:false,checks:checked,page_errors:errors,source_path:path.join(out,'source-path.png'),git_path:path.join(out,'git-investigation.png')},null,2)+'\n');
    console.log(JSON.stringify({checks:checked,page_errors:errors}));
  } finally { await browser.close(); }
})().catch(error=>{console.error(error);process.exitCode=1});
