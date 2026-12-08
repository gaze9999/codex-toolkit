'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { createRequire } = require('node:module');

const lifecycle = [
  'ngOnChanges', 'ngOnInit', 'ngDoCheck', 'ngAfterContentInit', 'ngAfterContentChecked',
  'ngAfterViewInit', 'ngAfterViewChecked', 'ngOnDestroy',
];

function angularNames(ts, tree) {
  const names = new Map();
  const namespaces = new Set();
  for (const node of tree.statements) {
    if (!ts.isImportDeclaration(node) || node.moduleSpecifier.text !== '@angular/core') continue;
    const bindings = node.importClause?.namedBindings;
    if (!bindings || node.importClause.isTypeOnly) continue;
    if (ts.isNamespaceImport(bindings)) namespaces.add(bindings.name.text);
    else for (const item of bindings.elements) {
      if (!item.isTypeOnly) names.set(item.name.text, item.propertyName?.text ?? item.name.text);
    }
  }
  return function resolve(node) {
    if (node && ts.isCallExpression(node)) return resolve(node.expression);
    if (node && ts.isIdentifier(node)) return names.get(node.text);
    if (node && ts.isPropertyAccessExpression(node)) {
      if (ts.isIdentifier(node.expression) && namespaces.has(node.expression.text)) return node.name.text;
      const base = resolve(node.expression);
      if (node.name.text === 'required') return base;
    }
  };
}

function initializerRisk(ts, member, angular) {
  const references = new Set();
  let opaque = false;
  if (!ts.isPropertyDeclaration(member) || !member.initializer) return { references, opaque };
  function visit(node) {
    if (ts.isCallExpression(node)) {
      const plainSignal = node === member.initializer && ['input', 'output', 'model'].includes(angular(node))
        && node.arguments.every(argument => ts.isLiteralExpression(argument)
          || argument.kind === ts.SyntaxKind.TrueKeyword || argument.kind === ts.SyntaxKind.FalseKeyword);
      if (!plainSignal) opaque = true;
    }
    if (ts.isNewExpression(node) || node.kind === ts.SyntaxKind.SuperKeyword) opaque = true;
    if (ts.isPropertyAccessExpression(node) && node.expression.kind === ts.SyntaxKind.ThisKeyword) references.add(node.name.text);
    if (ts.isElementAccessExpression(node) && node.expression.kind === ts.SyntaxKind.ThisKeyword) {
      if (ts.isStringLiteral(node.argumentExpression)) references.add(node.argumentExpression.text);
      else opaque = true;
    }
    ts.forEachChild(node, visit);
  }
  visit(member.initializer);
  return { references, opaque };
}

function memberGroup(ts, member, name, decorators, angular) {
  const modifiers = (ts.getModifiers ? ts.getModifiers(member) : member.modifiers) ?? [];
  const has = kind => modifiers.some(modifier => modifier.kind === kind);
  const hidden = name.startsWith('#') || has(ts.SyntaxKind.PrivateKeyword) || has(ts.SyntaxKind.ProtectedKeyword);
  const field = ts.isPropertyDeclaration(member);
  const initializer = field ? angular(member.initializer) : undefined;
  if (ts.isConstructorDeclaration(member)) return { group: 'constructor', rank: 90 };
  if (has(ts.SyntaxKind.StaticKeyword)) {
    if (field && has(ts.SyntaxKind.ReadonlyKeyword)) return { group: 'static constants', rank: 0 };
    return;
  }
  if (decorators.includes('Input') || ['input', 'model'].includes(initializer)) return { group: 'inputs', rank: 10 };
  if (decorators.includes('Output') || initializer === 'output') return { group: 'outputs', rank: 20 };
  if (['ViewChild', 'ViewChildren', 'ContentChild', 'ContentChildren'].some(item => decorators.includes(item)) ||
      ['viewChild', 'viewChildren', 'contentChild', 'contentChildren'].includes(initializer)) return { group: 'view references', rank: 30 };
  if (field && initializer === 'inject') return { group: 'injected dependencies', rank: 70 };
  if (field) return hidden ? { group: 'internal state', rank: 80, contextual: true } : { group: 'view state', rank: 50, contextual: true };
  if (!hidden && (ts.isGetAccessorDeclaration(member) || ts.isSetAccessorDeclaration(member))) {
    return { group: 'public accessors', rank: 60, contextual: true };
  }
  if (ts.isMethodDeclaration(member)) {
    const hook = lifecycle.indexOf(name);
    if (hook >= 0) return { group: name, rank: 100 + hook };
    // Template handlers cannot be distinguished from other public methods by a class AST.
    return hidden ? { group: 'helpers', rank: 130, contextual: true } : { group: 'public operations', rank: 120, contextual: true };
  }
}

function findMemberOrder(ts, tree) {
  const angular = angularNames(ts, tree);
  const decoratorsOf = member => (ts.getDecorators ? ts.getDecorators(member) : member.decorators) ?? [];
  const candidates = [];
  let components = 0;
  for (const node of tree.statements) {
    if (!ts.isClassDeclaration(node) || !decoratorsOf(node).some(item => angular(item.expression) === 'Component')) continue;
    components++;
    const members = node.members.map((member, slot) => {
      const name = ts.isConstructorDeclaration(member) ? 'constructor' : member.name?.getText(tree);
      const decorators = decoratorsOf(member).map(item => angular(item.expression));
      const group = name && memberGroup(ts, member, name, decorators, angular);
      return { name, ...group, ...initializerRisk(ts, member, angular), slot,
        line: tree.getLineAndCharacterOfPosition(member.getStart(tree)).line + 1 };
    });
    let prior;
    for (const current of members) {
      if (current.rank === undefined) continue;
      if (prior && prior.rank > current.rank) {
        const dependency = current.references.has(prior.name) || prior.references.has(current.name);
        const uncertain = current.contextual || prior.contextual || current.opaque || prior.opaque ||
          current.slot - prior.slot > 1;
        const reason = dependency ? 'initializer-reference'
          : uncertain ? 'context-or-initializer-review' : 'explicit-group-order';
        candidates.push({
          component: node.name?.text ?? '(anonymous)', line: current.line,
          member: current.name, group: current.group, after: prior.name, afterGroup: prior.group, afterLine: prior.line,
          confidence: dependency ? 0.35 : uncertain ? 0.65 : 0.9, reason,
        });
      }
      prior = current;
    }
  }
  return { components, candidates };
}

function main(files) {
  if (!files.length || files.some(file => !file.endsWith('.ts'))) {
    console.error('Usage: node check_member_order.cjs <file.ts> [...files]');
    return 2;
  }
  const results = files.map(file => {
    try {
      const ts = createRequire(path.resolve(file))('typescript');
      const source = fs.readFileSync(file, 'utf8');
      const tree = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true);
      if (tree.parseDiagnostics.length) return { file, error: 'TypeScript syntax could not be parsed' };
      return { file, ...findMemberOrder(ts, tree) };
    } catch (error) {
      return { file, error: error.code === 'MODULE_NOT_FOUND'
        ? 'TypeScript is unavailable in the source workspace' : 'Unable to read or analyze the source file' };
    }
  });
  console.log(JSON.stringify({ files: results }, null, 2));
  return results.some(result => result.error) ? 2 : 0;
}

if (require.main === module) process.exitCode = main(process.argv.slice(2));
module.exports = { findMemberOrder };
