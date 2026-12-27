// Developer-only build. Share frequently repeated property names and strings
// before minification. All DOM and wire names keep their original values.
const {execFileSync} = require('node:child_process');
const {readFileSync, writeFileSync} = require('node:fs');
const {createHash} = require('node:crypto');
const source = readFileSync('src/app.js', 'utf8');
const styles = readFileSync('src/styles.css', 'utf8');
const html = readFileSync('src/index.html', 'utf8');
const hash = createHash('sha256').update(source+styles+html).digest('base64url');
function run(args, input) {
  return execFileSync('npx', ['--yes', ...args], {input, encoding:'utf8', maxBuffer:8<<20});
}

const tree = JSON.parse(run(['acorn@8.15.0','--ecma2022','--compact'], source));
const uses = new Map(), edits = [];
function visit(node, parent) {
  if (!node || typeof node !== 'object') return;
  let {start,end} = node;
  let name, property = false;
  // Let esbuild merge adjacent block-scoped declarations in the shipped copy.
  if (node.type==='VariableDeclaration' && node.kind==='const')
    edits.push({start,end:start+5,text:'let'});
  if (node.type==='MemberExpression' && !node.computed && node.property.type==='Identifier') {
    // obj.key -> obj[k], obj?.key -> obj?.[k]. Preserve the method receiver.
    name = node.property.name;
    start = node.property.start;
    if (!node.optional) {
      if (source[start-1]!=='.') throw Error('Expected . before '+name);
      start--;
    }
    property = true;
  } else if (node.type==='Literal' && typeof node.value==='string' &&
             !parent.directive && parent.key!==node) {
    name = node.value;
  }
  if (name) {
    if (!uses.has(name)) uses.set(name, []);
    uses.get(name).push({start,end,property});
  }
  for (const child of Object.values(node)) visit(child,node);
}
visit(tree);

const ids = [], names = [];
for (const [name,refs] of uses) {
  // Estimate a two-character variable and two brackets for each property.
  const saved = refs.reduce((n,r)=>n+r.end-r.start-(r.property?4:2),0);
  if (name.includes('~') || refs.length<2 || saved<name.length+5) continue;
  const id = '__intern'+ids.length;
  if (source.includes(id)) throw Error('Reserved bundle identifier '+id);
  ids.push(id);
  names.push(name);
  for (const {start,end,property} of refs)
    edits.push({start,end,text:property?'['+id+']':id});
}
let code = source;
for (const {start,end,text} of edits.sort((a,b)=>b.start-a.start))
  code = code.slice(0,start)+text+code.slice(end);

// A single delimited literal avoids repeated quotes for the shared keys.
const bindings = 'const ['+ids.join(',')+']='+JSON.stringify(names.join('~'))+'.split("~");';
const banner = '// sh bundle.sh '+hash;
const output = run(['esbuild@0.25.12','--minify','--charset=utf8','--format=iife'],
  bindings+'\n'+code);
writeFileSync('assets/app.js', banner+'\n'+output);
writeFileSync('assets/styles.css', run(['esbuild@0.25.12','--loader=css','--minify','--charset=utf8'],
  styles));
// Remove line breaks between block tags. Keep spaces inside translated labels.
writeFileSync('assets/index.html',html.replace(/>\n</g,'><'));
