/** Generate a declaration inventory without executing imported code.
 * npm install --prefix target/compat --ignore-scripts typescript@5.9.3
 * node tools/herdr-inventory.cjs [declaration directory] [package directories...]
 */
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const ts = require("../target/compat/node_modules/typescript");
const base = process.argv[2] || path.join(require("node:os").homedir(), ".config/herdr-app");
const hash = s => crypto.createHash("sha256").update(s).digest("hex");
const read = p => fs.readFileSync(p, "utf8");
const declarations = [], versions = {}, packages = [];
const parse = (file, text) => ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true);
function declarationsOf(nodes, owner, file) {
  for (const n of nodes) {
    if (ts.isModuleDeclaration(n)) {
      if (n.body?.statements) declarationsOf(n.body.statements, n.name.text, file);
      continue;
    }
    if (!["gpui-kit","gpui-base","herdr"].includes(owner.split(".")[0])) continue;
    if (ts.isVariableStatement(n)) { declarationsOf(n.declarationList.declarations, owner, file); continue; }
    const name = n.name?.getText() || (ts.isConstructorDeclaration(n) ? "constructor" : undefined);
    if (!name) continue;
    const key = owner+"."+name;
    const signature = n.getText().split("{")[0].trim();
    declarations.push({key, kind:ts.SyntaxKind[n.kind], signature: n.members ? signature : n.getText(), file,
      line:n.getSourceFile().getLineAndCharacterOfPosition(n.getStart()).line+1, status:"unverified"});
    if (n.members) declarationsOf(n.members,key,file);
  }
}
for (const file of ["gpui-kit.d.ts","herdr.d.ts"]) {
  const text=read(path.join(base,file));
  versions[file]=hash(text);
  if (file==="gpui-kit.d.ts") versions.shell=text.match(/gpui-shell ([0-9.]+[0-9])/i)?.[1];
  const ast=parse(file,text);
  if(ast.parseDiagnostics.length) throw Error("Invalid declarations in "+file);
  declarationsOf(ast.statements,"herdr",file);
}
for(const dir of process.argv.slice(3)) {
  const imports=new Set(),calls=new Set(),digest=crypto.createHash("sha256");
  const files=fs.readdirSync(dir,{recursive:true}).filter(f=>/^(mods|layouts)[\\/]/.test(f)&&/\.(js|json)$/.test(f)).sort();
  for(const file of files){
    const text=read(path.join(dir,file));
    digest.update(file.replaceAll("\\","/")).update("\0").update(text).update("\0");
    if(!file.endsWith(".js")) continue;
    function visit(n){
      if(ts.isImportDeclaration(n)){
        const mod=n.moduleSpecifier.text;
        if(!mod.startsWith(".")) for(const e of n.importClause?.namedBindings?.elements||[])
          imports.add(mod+"."+(e.propertyName||e.name).text);
      }
      if(ts.isCallExpression(n)&&ts.isPropertyAccessExpression(n.expression)) calls.add(n.expression.name.text);
      ts.forEachChild(n,visit);
    }
    visit(parse(file,text));
  }
  packages.push({name:path.basename(dir),sourceDigest:digest.digest("hex"),imports:[...imports].sort(),callNames:[...calls].sort()});
}
// Export presence alone says nothing about rendering or interaction semantics.
const bridge = read("crates/agentdeck-app/src/layout_engine.rs");
const exportsFound = new Set();
for (const [symbol,mod] of [["KIT","gpui-kit"],["BASE","gpui-base"],["HERDR","herdr"]]) {
  const body = bridge.split("const "+symbol+": &str = ")[1]?.split("\n\n")[0]?.split("\nconst ")[0];
  if (!body) throw Error("Missing bridge "+symbol);
  const source = parse(mod+".js",body.trim().replace(/^(r#)?"/,"").replace(/"#?;$/,""));
  for (const node of source.statements) {
    if (!node.modifiers?.some(m=>m.kind===ts.SyntaxKind.ExportKeyword)) continue;
    if (ts.isVariableStatement(node)) {
      for (const decl of node.declarationList.declarations) exportsFound.add(mod+"."+decl.name.text);
    } else if (node.name) exportsFound.add(mod+"."+node.name.text);
  }
}
const stubs = new Set(["home","notify","knownAgents","setBadge","checking","exec","watchFolder"].map(n=>"herdr."+n));
for (const pkg of packages) {
  pkg.missing = pkg.imports.filter(n=>!exportsFound.has(n));
  pkg.stubbed = pkg.imports.filter(n=>stubs.has(n));
  console.log(pkg.name, {missing:pkg.missing,stubbed:pkg.stubbed});
}
if(!declarations.length) throw Error("Empty inventory");
fs.mkdirSync("target/compat",{recursive:true});
fs.writeFileSync("target/compat/inventory.json",JSON.stringify({versions,packages,declarations},null,2));
console.log(versions,packages.map(p=>[p.name,p.imports.length]));
for(const mod of ["gpui-kit","gpui-base","herdr"]) console.log(mod,declarations.filter(d=>d.key.startsWith(mod+".")).length);
