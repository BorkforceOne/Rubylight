// Finds the texts people read or hear in a Svelte component or a TypeScript module and wraps
// them in a lookup (src/lib/i18n.ts). The English text is the key, so the sources stay as they
// are and a text without a translation stays English. How it works: rust/web/i18n/README.md.
import { parse } from 'svelte/compiler';
import MagicString from 'magic-string';
import { AMBIGUOUS, NOT_TEXT, SMALL_WORDS } from './words.mjs';

const MODULE_OPEN = '<script module lang="ts">';

/** Attributes of an HTML element that people read or hear. */
const TEXT_ATTRIBUTES = new Set([
  'title', 'placeholder', 'alt', 'label', 'aria-label', 'aria-description', 'aria-roledescription', 'aria-valuetext',
  'aria-placeholder', 'data-label',
]);
/** Properties of a component that never hold a text. */
const PLAIN_PROPS = new Set([
  'class', 'id', 'href', 'icon', 'tone', 'variant', 'size', 'type', 'value', 'key', 'style', 'src', 'for', 'role',
  'target', 'rel', 'autocomplete', 'inputmode', 'pattern', 'method', 'action', 'form', 'slot', 'as', 'kind',
  'describedby',
]);
/** Elements that sit inside a sentence. */
const INLINE = new Set(['a', 'abbr', 'b', 'bdi', 'button', 'cite', 'code', 'em', 'i', 'kbd', 'mark', 'q', 's', 'small', 'span', 'strong', 'sub', 'sup', 'time', 'u', 'var']);
/** Elements whose own words are typed or run as they are. */
const LITERAL = new Set(['code', 'kbd', 'pre', 'samp']);
/** Elements that may hold only text. */
const TEXT_ONLY = new Set(['option', 'textarea', 'title']);
/** Calls whose words are looked up, compared, logged or sent to the PC (`key('Enter')`), never shown. */
const PLAIN_CALLS = new Set([
  'addEventListener', 'removeEventListener', 'querySelector', 'querySelectorAll', 'closest', 'matches', 'createElement',
  'createElementNS', 'getItem', 'setItem', 'removeItem', 'getContext', 'setContext', 'getElementById', 'setProperty',
  'getPropertyValue', 'setAttribute', 'getAttribute', 'removeAttribute', 'hasAttribute', 'split', 'test', 'exec', 'match',
  'matchAll', 'debug', 'log', 'info', 'warn', 'dispatchEvent', 'postMessage', 'append', 'subtle', 'importKey', 'fetch', 'key',
]);
/** Calls that compare a text with another: their words follow a translation but are no text of their own. */
const COMPARING_CALLS = new Set(['includes', 'startsWith', 'endsWith', 'indexOf', 'has', 'get', 'delete', 'replace', 'replaceAll']);
const PLAIN_CONSTRUCTORS = new Set(['RegExp', 'CustomEvent', 'Event', 'URL', 'Headers', 'DOMException', 'KeyboardEvent', 'Worker', 'AudioWorkletNode']);
/** Helpers that write a number and its noun: which arguments are the count, one and many. */
const COUNTERS = {
  __proto__: null,
  plural: (args) => args.length === 3 && [args[1].value, args[2].value],
  counted: (args) => args.length === 2 && typeof args[1].value === 'string' && [args[1].value, `${args[1].value}s`],
};
/** Where a number's text goes straight to the page or is handed back to be shown. */
const SHOWN = new Set(['ExpressionTag', 'ConditionalExpression', 'ReturnStatement', 'ArrowFunctionExpression']);
const DATE_CALLS = new Set(['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString']);
const MOST_VARIANTS = 8;

/** Four words in a row are a sentence, whatever else it holds. */
const SPOKEN = /\p{L}{2,} \p{L}+ \p{L}+ \p{L}{2,}/u;
const letters = (text) => /\p{L}{2}/u.test(text);
/** "30 s": seconds are the one unit of a single letter that other languages write differently. */
const SECONDS = /^\{\w+\} s$/;
/** As HTML does: a written non-breaking space keeps a number and its unit together. */
const squash = (text) => text.replace(/[\t\n\f\r ]+/g, ' ');

/** Whether a written string is something to read, not an identifier, a path, a colour or a class list. */
export function isText(text, file = '', property = false) {
  const value = text.trim();
  if (!letters(value) || refused(value, file)) return false;
  if (Object.hasOwn(SMALL_WORDS, value)) return SMALL_WORDS[value].includes(file);
  if (/^[A-Z]:\\|^%\w+%|^HK(CU|LM)\\|^data:|^\S+\.\w{2,4}$|^X-|^[a-z]+_[a-z_]+$|^\(?(max|min)-(width|height):|^\((pointer|hover|prefers-)|\w="|^(min|max|clamp)\(/.test(value)) return false;
  if (/[<>]\w|:\/\/|var\(|calc\(|^[#/.?&]|^--|\\\\|^[a-z]+:\S+$|^\w+\([^ ]*$|^[MLHVCSQTAZmlhvcsqtaz]\s?-?[\d.]+[ ,-]+[\d.]/.test(value) && !SPOKEN.test(value)) return false;
  if (/\s/.test(value)) {
    // Class lists, media queries and CSS values have no capital, no sentence and often a dash or a digit unit.
    if (!property && /^[a-z0-9 _:.()%,/-]+$/.test(value) && /(^|\s)([a-z0-9]+[-_][a-z0-9_-]+|\d+(px|fr|ms|s|deg|rem|em)|var|inherit|none|auto|solid|ease)(\s|$|,)/.test(value) && !/[a-z]{2,} [a-z]{2,} [a-z]{2,} [a-z]{2,}/.test(value)) return false;
    return true;
  }
  // One word: a label starts with a capital and goes on in small letters.
  return /^[“"(]?\p{Lu}[\p{Ll}’'-]+[\p{L}’'-]*[….:!?,)”"]*$/u.test(value) && !/\p{Ll}\p{Lu}/u.test(value);
}

function refused(value, file) {
  const rule = Object.hasOwn(NOT_TEXT, value) && NOT_TEXT[value];
  return rule === true || (Array.isArray(rule) && rule.some((part) => file.startsWith(part)));
}

/**
 * Wrap the texts of one source file.
 * `file` is the path from rust/web/src with forward slashes; `runtime` is the import path of i18n.ts.
 * Returns the code, its source map and every text with its place.
 */
export function transform(source, { file, runtime }) {
  const svelte = file.endsWith('.svelte');
  const offset = svelte ? 0 : MODULE_OPEN.length;
  const text = svelte ? source : `${MODULE_OPEN}${source}\n</script>`;
  const ast = parse(text, { modern: true });
  const messages = [];
  const weak = [];
  const notes = [];
  const used = new Set();
  const lineOf = lines(text);
  /** Whether the sentence being written holds tags, so a `<` in a value must not read as one. */
  let tagged = false;
  /** What the text belongs to, for its translators: an element, a call or an object's property. */
  let place = '';
  const within = (name, run) => {
    const before = place;
    place = name || before;
    run();
    place = before;
  };
  const slice = (node) => text.slice(node.start, node.end);
  const helper = (name) => {
    used.add(name);
    return `__${name}`;
  };

  /** Remember a text and return its key, with the meaning it has in this file when it has several. */
  const record = (key, node, kind, extra = {}) => {
    const senses = Object.hasOwn(AMBIGUOUS, key) && AMBIGUOUS[key];
    const sense = senses && Object.keys(senses).find((name) => senses[name].some((part) => typeof part === 'string' ? file.startsWith(part) : file === part.file && (place ?? '') === part.place));
    const full = sense ? `${key}##${sense}` : key;
    messages.push({ key: full, file, line: lineOf(node.start), kind, ...(place && { place }), ...extra });
    return full;
  };

  /** Apply edits (start, end, text) to a node's source. */
  const written = (node) => {
    const edits = [];
    visit(node, null, null, edits);
    return patch(text, node.start, node.end, edits);
  };

  // ---- messages: a list of parts, `text`, `value` (code), `choice` (two part lists) and `tag` ----

  const join = (parts) => {
    const out = [];
    for (const part of parts) {
      const last = out.at(-1);
      if (part.type === 'text' && last?.type === 'text') last.text += part.text;
      else if (part.type !== 'text' || part.text) out.push({ ...part });
    }
    return out;
  };

  /** The parts of an expression written into a sentence. */
  const partsOf = (node, depth = 0) => {
    if (node.type === 'Literal' && typeof node.value === 'string') return [{ type: 'text', text: node.value }];
    if (node.type === 'TemplateLiteral') {
      const parts = [];
      node.quasis.forEach((quasi, index) => {
        parts.push({ type: 'text', text: quasi.value.cooked });
        const inner = node.expressions[index];
        if (inner) parts.push(...partsOf(inner, depth + 1));
      });
      return join(parts);
    }
    if (node.type === 'BinaryExpression' && node.operator === '+' && hasWords(node)) return join([...partsOf(node.left, depth), ...partsOf(node.right, depth)]);
    if (node.type === 'ConditionalExpression') {
      const yes = partsOf(node.consequent, depth + 1);
      const no = partsOf(node.alternate, depth + 1);
      const words = [...yes, ...no].some((part) => part.type !== 'value' && (part.type !== 'text' || letters(part.text)));
      const nouns = isOne(node.test) || isMany(node.test);
      if (words || nouns) return [{ type: 'choice', test: node.test, yes, no }];
    }
    const counter = node.type === 'CallExpression' && node.callee.type === 'Identifier' && COUNTERS[node.callee.name]?.(node.arguments);
    if (counter && counter.every((word) => typeof word === 'string')) {
      const count = node.arguments[0];
      return [
        { type: 'value', node: count }, { type: 'text', text: ' ' },
        { type: 'choice', test: { one: true, count }, yes: [{ type: 'text', text: counter[0] }], no: [{ type: 'text', text: counter[1] }] },
      ];
    }
    return [{ type: 'value', node }];
  };

  const hasWords = (node) => node.type === 'Literal' ? typeof node.value === 'string'
    : node.type === 'TemplateLiteral' ? true
    : node.type === 'BinaryExpression' && node.operator === '+' && (hasWords(node.left) || hasWords(node.right));

  /** Turn parts into code. `markup` prints nothing for null and undefined, as Svelte does. */
  const message = (parts, node, kind, markup) => {
    parts = join(parts);
    const cut = parts.findIndex((part) => part.type === 'choice' && [part.yes, part.no].every(ownSentence) && [part.yes, part.no].some((list) => list.length));
    // A choice between whole sentences is a text of its own.
    if (cut >= 0 && parts.length > 1) {
      return [parts.slice(0, cut), [parts[cut]], parts.slice(cut + 1)].filter((list) => list.length)
        .map((list) => message(list, node, kind, markup)).join(' + ');
    }
    if (cut >= 0) {
      const { test, yes, no } = parts[0];
      return `(${condition(test)} ? ${message(yes, node, kind, markup) || "''"} : ${message(no, node, kind, markup) || "''"})`;
    }
    return spaced(parts, (inner) => variants(inner, node, kind, markup));
  };

  /** Spaces around a text stay outside its key. */
  const spaced = (parts, make) => {
    if (!parts.length) return "''";
    const list = parts.map((part) => ({ ...part }));
    let before = '';
    let after = '';
    if (list[0].type === 'text') {
      before = list[0].text.match(/^\s*/)[0];
      list[0].text = list[0].text.slice(before.length);
    }
    const last = list.at(-1);
    if (last.type === 'text') {
      after = last.text.match(/\s*$/)[0];
      last.text = last.text.slice(0, last.text.length - after.length);
    }
    const inner = list.filter((part) => part.type !== 'text' || part.text);
    const code = inner.length ? make(inner) : "''";
    return [before && JSON.stringify(before), code, after && JSON.stringify(after)].filter(Boolean).join(' + ');
  };

  const variants = (parts, node, kind, markup) => {
    const plurals = parts.filter((part) => part.type === 'choice' && counted(part));
    if (new Set(plurals.map((part) => slice(counted(part).count))).size > 1) {
      // Two counts in one sentence: each count with its noun is a text of its own.
      const own = nested(parts, plurals, node, kind, markup);
      if (own) return variants(own, node, kind, markup);
    }
    const at = parts.findIndex((part) => part.type === 'choice' && !counted(part));
    if (at >= 0) {
      const choices = parts.filter((part) => part.type === 'choice').length;
      const { test, yes, no } = parts[at];
      if (2 ** choices > MOST_VARIANTS) {
        const value = `(${condition(test)} ? ${message(yes, node, kind, markup)} : ${message(no, node, kind, markup)})`;
        return variants(parts.with(at, { type: 'value', code: value, name: 'part' }), node, kind, markup);
      }
      const branch = (list) => spaced(join([...parts.slice(0, at), ...list, ...parts.slice(at + 1)]), (inner) => variants(inner, node, kind, markup));
      return `(${condition(test)} ? ${branch(yes)} : ${branch(no)})`;
    }
    const plural = parts.findIndex((part) => part.type === 'choice');
    if (plural >= 0) {
      const { test } = parts[plural];
      const { count, one } = counted(parts[plural]);
      const args = argumentsOf();
      const same = (part) => part.type === 'choice' && counted(part) && slice(counted(part).count) === slice(count);
      // Every word that follows this count takes its form; any other choice is a value of its own.
      const form = (single) => {
        const list = join(parts.flatMap((part) => same(part) ? (counted(part).one === single ? part.yes : part.no) : [part]));
        const settled = list.map((part) => part.type === 'choice' ? { type: 'value', code: message([part], node, kind, markup), name: 'part' } : part);
        return squash(keyOf(settled, args)).trim();
      };
      const singular = form(true);
      const many = form(false);
      const key = record(`${singular} || ${many}`, node, kind, { args: args.names() });
      return `${helper('tn')}(${one ? condition(test) : `!(${condition(test)})`}, ${written(count)}, ${JSON.stringify(key)}${args.code(markup)})`;
    }
    const args = argumentsOf();
    const key = squash(keyOf(parts, args));
    if (!SECONDS.test(key) && !letters(key.replace(/\{[^}]*\}|<\/?\w+>/g, ''))) {
      // Nothing to translate, only values and signs.
      return plainly(parts, markup);
    }
    const full = record(key, node, kind, args.names().length ? { args: args.names(), source: squash(slice(node)).slice(0, 300) } : {});
    return `${helper('t')}(${JSON.stringify(full)}${args.code(markup)})`;
  };

  const plainly = (parts, markup) => parts.map((part) => part.type === 'text' ? JSON.stringify(part.text) : `\`\${${valueCode(part)}${markup ? " ?? ''" : ''}}\``).join(' + ') || "''";

  const nested = (parts, plurals, node, kind, markup) => {
    let list = parts;
    for (const part of plurals.slice(0)) {
      const at = list.indexOf(part);
      const { count } = counted(part);
      const number = at >= 2 && list[at - 1].type === 'text' && /^\s+$/.test(list[at - 1].text) && list[at - 2].type === 'value' && list[at - 2].node && slice(list[at - 2].node) === slice(count);
      if (!number) return null;
      const noun = part.no.length === 1 && part.no[0].type === 'text' ? part.no[0].text.trim() : 'count';
      const code = variants(list.slice(at - 2, at + 1), node, kind, markup);
      list = [...list.slice(0, at - 2), { type: 'value', code, name: nameFrom(noun) }, ...list.slice(at + 1)];
    }
    return list;
  };

  const condition = (test) => test.one ? `(${written(test.count)}) === 1` : written(test);

  /** `n === 1`, `n !== 1` or `n > 1`: the count and which branch is singular. */
  const counted = ({ test, yes, no }) => {
    if (test.one) return { count: test.count, one: true };
    if (isOne(test)) return { count: test.left, one: true };
    if (!isMany(test)) return null;
    // `n > 1 ? ` · ${n} more` : ''` adds words, it is no plural; `n > 1 ? 's' : ''` is one.
    if (test.operator === '>' && !letters(words(no)) && words(yes).trim().length > 3) return null;
    return { count: test.left, one: false };
  };

  const valueCode = (part) => {
    if (part.code) return part.code;
    const code = written(part.node);
    return isFixed(part.node) ? `${helper('dec')}(${code})` : code;
  };

  const argumentsOf = () => {
    const taken = new Map();
    return {
      add(part) {
        const code = valueCode(part);
        for (const [name, known] of taken) if (known.code === code) return name;
        const base = part.name ?? nameOf(part.node);
        let name = base;
        for (let n = 2; taken.has(name); n++) name = `${base}${n}`;
        taken.set(name, { code });
        return name;
      },
      names: () => [...taken.keys()],
      code: (markup) => taken.size
        ? `, { ${[...taken].map(([name, { code }]) => `${name}: ${tagged ? `${helper('raw')}(${code})` : markup ? `(${code}) ?? ''` : code}`).join(', ')} }` : '',
    };
  };

  const keyOf = (parts, args) => parts.map((part) => part.type === 'text' ? part.text : part.type === 'tag' ? part.key : `{${args.add(part)}}`).join('');

  // ---- walking ----

  const visitAll = (nodes, parent, key, edits) => {
    for (const node of nodes) if (node) visit(node, parent, key, edits);
  };

  const children = (node, edits, skip = []) => {
    for (const key in node) {
      if (key === 'type' || key === 'start' || key === 'end' || key === 'loc' || key === 'typeAnnotation' || key === 'typeArguments' || key === 'typeParameters' || key === 'returnType' || skip.includes(key)) continue;
      const value = node[key];
      if (Array.isArray(value)) visitAll(value, node, key, edits);
      else if (value && typeof value === 'object' && typeof value.type === 'string') visit(value, node, key, edits);
    }
  };

  /** Words that only follow a translation: comparisons, map keys. Not in the catalogue by themselves. */
  const follow = (node, edits, brackets = false) => {
    if (node?.type === 'Literal' && typeof node.value === 'string' && isText(node.value, file)) {
      weak.push({ key: node.value, file, line: lineOf(node.start) });
      const code = `${helper('t')}(${JSON.stringify(node.value)})`;
      edits.push({ start: node.start, end: node.end, text: brackets ? `[${code}]` : code });
      return true;
    }
    return false;
  };

  function visit(node, parent, key, edits) {
    switch (node.type) {
      case 'Root':
        if (node.module) children(node.module, edits, ['attributes']);
        if (node.instance) children(node.instance, edits, ['attributes']);
        visit(node.fragment, node, 'fragment', edits);
        return;
      case 'StyleSheet':
      case 'ImportDeclaration':
      case 'ExportAllDeclaration':
      case 'Comment':
      case 'DebugTag':
        return;
      case 'Fragment':
        fragment(node, parent, edits);
        return;
      case 'RegularElement':
      case 'SvelteElement':
      case 'Component':
      case 'SvelteComponent':
      case 'SvelteSelf':
      case 'TitleElement':
      case 'SvelteHead':
      case 'SvelteWindow':
      case 'SvelteDocument':
      case 'SvelteBody':
      case 'SlotElement':
      case 'SvelteFragment':
      case 'SvelteBoundary':
        element(node, edits);
        return;
      case 'StyleDirective':
      case 'ClassDirective':
        if (node.expression && node.expression.type !== 'Identifier') visit(node.expression, node, 'expression', edits);
        return;
      default:
    }
    if (node.type.startsWith('TS')) {
      // `x as T`, `x!` and `x satisfies T` hold an expression; everything else is types only.
      if (node.expression && !node.type.endsWith('Type')) visit(node.expression, node, 'expression', edits);
      return;
    }
    expression(node, parent, key, edits);
  }

  function expression(node, parent, key, edits) {
    switch (node.type) {
      case 'Literal':
        if (typeof node.value === 'string' && isText(node.value, file)) literal(node, parent, key, edits);
        return;
      case 'TemplateLiteral':
        if (template(node, parent, edits)) return;
        break;
      case 'TaggedTemplateExpression':
        return;
      case 'BinaryExpression':
        if (node.operator === '+' && hasWords(node) && template(node, parent, edits)) return;
        if (['===', '!==', '==', '!='].includes(node.operator)) {
          for (const [side, other] of [[node.left, node.right], [node.right, node.left]]) {
            if (side.type === 'Literal' && other.type === 'MemberExpression' && other.property.name === 'unit' && typeof side.value === 'string') {
              edits.push({ start: side.start, end: side.end, text: `${helper('t')}(${JSON.stringify(side.value)})` });
              continue;
            }
            if (side.type === 'Literal' && other.type === 'MemberExpression' && ['key', 'code', 'type', 'state', 'level'].includes(other.property.name)) continue;
            if (!follow(side, edits)) visit(side, node, null, edits);
          }
          return;
        }
        break;
      case 'SwitchCase':
        if (node.test && !follow(node.test, edits)) visit(node.test, node, 'test', edits);
        visitAll(node.consequent, node, 'consequent', edits);
        return;
      case 'Property':
        // The host reads schema values verbatim, even multi-word choices like 'front edge sync'.
        if (file.startsWith('lib/schema/') && ['value', 'default', 'aliases'].includes(node.key.name)) return;
        if (!node.shorthand && !node.computed && node.key.name === 'unit' && unit(node.value, edits)) return;
        // `{ title = 'Untitled' }`: only the default is written here.
        if (node.shorthand) {
          if (node.value.type === 'AssignmentPattern') visit(node.value.right, node.value, 'right', edits);
          return;
        }
        if (node.computed) visit(node.key, node, 'key', edits);
        else if (node.key.type === 'Literal') follow(node.key, edits, true);
        within(propertyPlace(node, parent), () => visit(node.value, node, 'value', edits));
        return;
      case 'PropertyDefinition':
      case 'MethodDefinition':
        if (node.computed) visit(node.key, node, 'key', edits);
        if (node.value) visit(node.value, node, 'value', edits);
        return;
      case 'MemberExpression':
        visit(node.object, node, 'object', edits);
        if (node.computed && !follow(node.property, edits)) visit(node.property, node, 'property', edits);
        return;
      case 'CallExpression':
        call(node, parent, edits);
        return;
      case 'NewExpression':
        if (node.callee.type === 'Identifier' && PLAIN_CONSTRUCTORS.has(node.callee.name)) return;
        if (isIntl(node.callee)) {
          localeArgument(node, edits);
          return;
        }
        visitAll(node.arguments, node, 'arguments', edits);
        return;
      default:
    }
    children(node, edits);
  }

  /** What stands after a number (`unit: 'ms'`) is a text however short it is. */
  function unit(node, edits) {
    if (node.type !== 'Literal' || typeof node.value !== 'string' || !/^\p{L}/u.test(node.value)) return false;
    const key = record(node.value, node, 'script');
    edits.push({ start: node.start, end: node.end, text: `${helper('t')}(${JSON.stringify(key)})` });
    return true;
  }

  function literal(node, parent, key, edits) {
    const own = node.value.trim();
    const [before, after] = node.value.split(own);
    const full = record(squash(own), node, 'script');
    const code = [before && JSON.stringify(before), `${helper('t')}(${JSON.stringify(full)})`, after && JSON.stringify(after)].filter(Boolean).join(' + ');
    edits.push({ start: node.start, end: node.end, text: before || after ? `(${code})` : code });
  }

  function template(node, parent, edits) {
    const parts = partsOf(node);
    const flat = words(parts);
    if (flat !== '\u0001 s' && (!letters(flat) || !isTemplateText(flat))) return false;
    edits.push({ start: node.start, end: node.end, text: `(${message(parts, node, 'script', false)})` });
    return true;
  }

  function call(node, parent, edits) {
    const name = node.callee.type === 'MemberExpression' ? node.callee.property.name : node.callee.name;
    // A number written out for reading gets the language's decimal sign; one inside another string is data.
    if (isFixed(node) && !file.endsWith('cover-generator.ts') && (SHOWN.has(parent?.type) || isPercent(parent))) {
      edits.push({ start: node.start, end: node.end, text: `${helper('dec')}(${plainCall(node)})` });
      return;
    }
    visit(node.callee, node, 'callee', edits);
    if (DATE_CALLS.has(name)) {
      localeArgument(node, edits);
      return;
    }
    if (COUNTERS[name] && node.callee.type === 'Identifier') {
      const parts = partsOf(node);
      if (parts.length > 1) {
        edits.push({ start: node.start, end: node.end, text: `(${message(parts, node, 'script', false)})` });
        return;
      }
    }
    if (node.callee.type === 'MemberExpression' && (node.callee.object.name === 'console' || PLAIN_CALLS.has(name))) {
      visitAll(node.arguments.filter((arg) => !['Literal', 'TemplateLiteral'].includes(arg.type)), node, 'arguments', edits);
      return;
    }
    if (node.callee.type === 'Identifier' && PLAIN_CALLS.has(name)) return;
    if (node.callee.type === 'MemberExpression' && COMPARING_CALLS.has(name)) {
      node.arguments.forEach((arg, index) => {
        if ((name === 'replace' || name === 'replaceAll') && index === 1) visit(arg, node, 'arguments', edits);
        else if (!follow(arg, edits)) visit(arg, node, 'arguments', edits);
      });
      return;
    }
    within(typeof name === 'string' && /^[a-z]/.test(name) ? `${name}()` : '', () => visitAll(node.arguments, node, 'arguments', edits));
  }

  const plainCall = (node) => {
    const inner = [];
    visit(node.callee, node, 'callee', inner);
    return patch(text, node.start, node.end, inner);
  };

  /** Dates and numbers follow the chosen language; English keeps the browser's own. */
  function localeArgument(node, edits) {
    const [first, ...rest] = node.arguments;
    const locale = `${helper('locale')}()`;
    const open = !first || (first.type === 'Identifier' && first.name === 'undefined') || (first.type === 'ArrayExpression' && !first.elements.length);
    if (!first) edits.push({ start: node.end - 1, end: node.end - 1, text: locale });
    else if (open) edits.push({ start: first.start, end: first.end, text: locale });
    else visit(first, node, 'arguments', edits);
    visitAll(rest, node, 'arguments', edits);
  }

  function element(node, edits) {
    if (node.type === 'RegularElement' && ['script', 'style', 'svg'].includes(node.name) && node.name !== 'svg') return;
    if ((node.attributes ?? []).some((attribute) => attribute.type === 'Attribute' && attribute.name === 'translate')) return;
    const component = node.type !== 'RegularElement' && node.type !== 'SvelteElement';
    if (node.expression) visit(node.expression, node, 'expression', edits);
    if (node.tag && typeof node.tag === 'object') visit(node.tag, node, 'tag', edits);
    for (const attribute of node.attributes ?? []) attributeOf(attribute, component, edits);
    if (LITERAL.has(node.name) && node.type === 'RegularElement') {
      for (const child of node.fragment.nodes) if (child.type !== 'Text') visit(child, node, 'fragment', edits);
      return;
    }
    if (node.fragment) within(node.name ? `<${node.name}>` : '', () => visit(node.fragment, node, 'fragment', edits));
  }

  function attributeOf(attribute, component, edits) {
    if (attribute.type === 'SpreadAttribute' || attribute.type === 'AttachTag') {
      visit(attribute.expression, attribute, 'expression', edits);
      return;
    }
    if (attribute.type === 'StyleDirective' || attribute.type === 'ClassDirective') {
      visit(attribute, null, null, edits);
      return;
    }
    if (attribute.type !== 'Attribute') {
      if (attribute.expression && attribute.expression.start !== attribute.expression.end) visit(attribute.expression, attribute, 'expression', edits);
      return;
    }
    const { name, value } = attribute;
    if (value === true) return;
    within(`${name}=`, () => attributeValue(attribute, component, edits));
  }

  function attributeValue(attribute, component, edits) {
    const { name, value } = attribute;
    const spoken = component ? !PLAIN_PROPS.has(name) : TEXT_ATTRIBUTES.has(name);
    const parts = Array.isArray(value) ? value : [value];
    if (!spoken) {
      if (component && Array.isArray(value) && value.length === 1 && value[0].type === 'Text' && isText(value[0].data, file)) notes.push({ key: value[0].data, file, line: lineOf(attribute.start), why: `plain ${name}` });
      // An event handler or a value computed in place may still hold texts.
      if (name === 'class' || name === 'style' || name === 'id' || name === 'href' || name === 'src') return;
      for (const part of parts) if (part.type === 'ExpressionTag' && part.expression.type !== 'Literal') visit(part.expression, part, 'expression', edits);
      return;
    }
    if (parts.length === 1 && parts[0].type === 'ExpressionTag') {
      visit(parts[0].expression, parts[0], 'expression', edits);
      return;
    }
    if (component && name === 'unit' && parts.length === 1 && parts[0].type === 'Text' && /^\p{L}/u.test(parts[0].data)) {
      const key = record(parts[0].data, attribute, 'property unit');
      edits.push({ start: attribute.start, end: attribute.end, text: `unit={${helper('t')}(${JSON.stringify(key)})}` });
      return;
    }
    const list = join(parts.flatMap((part) => part.type === 'Text' ? [{ type: 'text', text: part.data }] : partsOf(part.expression)));
    const flat = words(list);
    const fit = component ? (list.length === 1 ? isText(flat, file, true) : letters(flat) && isTemplateText(flat)) : letters(flat) && !refused(flat.trim(), file);
    if (component && !fit && letters(flat) && list.length === 1) notes.push({ key: flat, file, line: lineOf(attribute.start), why: `prop ${name}` });
    if (!fit) {
      for (const part of parts) if (part.type === 'ExpressionTag') visit(part.expression, part, 'expression', edits);
      return;
    }
    edits.push({ start: attribute.start, end: attribute.end, text: `${name}={${message(list, attribute, `${component ? 'property' : 'attribute'} ${name}`, true)}}` });
  }

  /** The text runs of a fragment: words, values and inline elements that make up one sentence. */
  function fragment(node, parent, edits) {
    const textOnly = TEXT_ONLY.has(parent?.name) || parent?.type === 'TitleElement';
    let run = [];
    const flush = () => {
      const list = run;
      run = [];
      if (list.length) sentence(list, parent, textOnly, edits);
    };
    for (const child of node.nodes) {
      if (child.type === 'Text' || child.type === 'ExpressionTag' || (child.type === 'RenderTag' && !textOnly) || (child.type === 'RegularElement' && INLINE.has(child.name) && !textOnly)) run.push(child);
      else {
        flush();
        visit(child, node, 'nodes', edits);
      }
    }
    flush();
  }

  const direct = (child) => child.type === 'Text' ? child.data
    : child.type === 'ExpressionTag' ? words(partsOf(child.expression)) : '';
  const hidden = (child) => child.attributes.some((attribute) => attribute.name === 'class' && attribute.value?.[0]?.data?.includes('visually-hidden'));
  /** An element without words at the end of a sentence stays outside it: a dot, or a name only screen readers get. */
  const wordless = (node) => node.type === 'Text' ? !node.data.trim() : node.type === 'Component' ? !node.fragment.nodes.length : node.type === 'RegularElement' && node.fragment.nodes.every(wordless);
  const empty = (child) => child.type === 'RenderTag' || child.type === 'RegularElement' && (child.fragment.nodes.every(wordless)
    || (hidden(child) && !letters(words(child.fragment.nodes.flatMap((inner) => inner.type === 'Text' ? [{ type: 'text', text: inner.data }] : inner.type === 'ExpressionTag' ? partsOf(inner.expression) : [])))));

  function sentence(list, parent, textOnly, edits) {
    const plainVisit = () => {
      for (const child of list) if (child.type !== 'Text') visit(child.type === 'ExpressionTag' ? child.expression : child, child, 'expression', edits);
    };
    while (list.length && (empty(list[0]) || (list[0].type === 'Text' && !list[0].data.trim()))) {
      if (list[0].type !== 'Text') visit(list[0], null, null, edits);
      list.shift();
    }
    while (list.length && (empty(list.at(-1)) || (list.at(-1).type === 'Text' && !list.at(-1).data.trim()))) {
      if (list.at(-1).type !== 'Text') visit(list.at(-1), null, null, edits);
      list.pop();
    }
    if (!list.some((child) => letters(direct(child)))) {
      plainVisit();
      return;
    }
    if (list.length === 1 && list[0].type === 'ExpressionTag') {
      visit(list[0].expression, list[0], 'expression', edits);
      return;
    }
    const first = list[0];
    const last = list.at(-1);
    const node = { start: first.start, end: last.end };
    // Values joined by signs only, a word standing alone in one of them: nothing to put together.
    const counts = list.length > 1 && list.some((child) => child.type === 'ExpressionTag' && partsOf(child.expression).some((part) => part.type === 'choice' && counted(part)));
    // "Paused on" or "Playing on" before a name: the name belongs into the sentence.
    const chosen = list.length > 1 && list.some((child) => child.type === 'RegularElement') && list.some((child) => child.type === 'ExpressionTag' && partsOf(child.expression).some((part) => part.type === 'choice'));
    const own = counts || chosen || list.some((child) => child.type === 'Text' && letters(child.data)) || list.some((child) => child.type === 'ExpressionTag' && child.expression.type === 'Literal' && letters(String(child.expression.value)));
    if (!own) {
      plainVisit();
      return;
    }
    const tags = [];
    const parts = join(list.flatMap((child) => {
      if (child.type === 'Text') return [{ type: 'text', text: child.data }];
      if (child.type === 'ExpressionTag') return partsOf(child.expression);
      return elementParts(child, tags);
    }));
    if (refused(squash(words(parts)).trim(), file)) {
      plainVisit();
      return;
    }
    // Spaces at the ends stay in the markup, where Svelte treats them as before.
    const lead = first.type === 'Text' ? first.data.match(/^\s*/)[0] : '';
    const trail = last.type === 'Text' ? last.data.match(/\s*$/)[0] : '';
    if (lead && parts[0].type === 'text') parts[0].text = parts[0].text.slice(lead.length);
    if (trail && parts.at(-1).type === 'text') parts.at(-1).text = parts.at(-1).text.slice(0, -trail.length);
    tagged = tags.length > 0;
    let code = message(parts, node, 'markup', true);
    tagged = false;
    if (tags.length) {
      const arms = tags.map((tag, index) => `{${index ? ':else ' : '#'}if __p.tag === ${JSON.stringify(tag.name)}}${tag.code}`).join('');
      code = `{#each ${helper('rich')}(${code}) as __p}${arms}{:else}{__p.text}{/if}{/each}`;
    } else code = `{${code}}`;
    edits.push({ start: node.start, end: node.end, text: lead + code + trail });
  }

  /** An element inside a sentence: `<a>words</a>` when it holds words, `{name}` when it holds a value. */
  function elementParts(node, tags) {
    if (node.type === 'RenderTag') {
      const name = nameOf(node.expression.callee ?? node.expression);
      tags.push({ name, code: slice(node) });
      return [{ type: 'tag', key: `<${name}/>` }];
    }
    const inner = node.fragment.nodes;
    const simple = inner.every((child) => child.type === 'Text' || child.type === 'ExpressionTag');
    const parts = simple ? join(inner.flatMap((child) => child.type === 'Text' ? [{ type: 'text', text: child.data }] : partsOf(child.expression))) : [];
    const open = () => {
      const edits = [];
      for (const attribute of node.attributes) attributeOf(attribute, false, edits);
      const from = inner[0].start;
      return patch(text, node.start, from, edits);
    };
    const unique = (base) => {
      let name = base;
      for (let n = 2; tags.some((tag) => tag.name === name); n++) name = `${base}${n}`;
      return name;
    };
    if (simple && !LITERAL.has(node.name) && letters(words(parts)) && !parts.some((part) => part.type === 'choice')) {
      const name = unique(node.name);
      // Svelte drops spaces written at the ends of an element, but not those of an expression.
      const trim = (inner[0].type === 'Text' && /^\s/.test(inner[0].data) ? '.trimStart()' : '') + (inner.at(-1).type === 'Text' && /\s$/.test(inner.at(-1).data) ? '.trimEnd()' : '');
      tags.push({ name, code: `${open()}{__p.text${trim}}</${node.name}>` });
      return [{ type: 'tag', key: `<${name}>` }, ...parts, { type: 'tag', key: `</${name}>` }];
    }
    const value = simple && parts.find((part) => part.type === 'value');
    const fixed = simple && parts.length === 1 && parts[0].type === 'text' ? parts[0].text.replace(/[^A-Za-z0-9]+/g, '_').replace(/^_+|_+$/g, '') : '';
    const name = unique(fixed || (value ? nameOf(value.node) : node.name));
    tags.push({ name, code: written(node) });
    return [{ type: 'tag', key: `<${name}/>` }];
  }

  const edits = [];
  visit(ast, null, null, edits);
  if (!used.size) return { code: source, map: null, messages, weak, notes };
  const out = new MagicString(source);
  for (const edit of edits) {
    const start = edit.start - offset;
    const end = edit.end - offset;
    if (start === end) out.appendLeft(start, edit.text);
    else out.overwrite(start, end, edit.text);
  }
  const names = [...used].map((name) => `${name} as __${name}`).join(', ');
  const line = `import { ${names} } from ${JSON.stringify(runtime)};`;
  if (!svelte) out.prepend(line);
  else {
    const script = ast.module ?? ast.instance;
    if (script) out.appendLeft(script.content.start, line);
    else out.prepend(`<script lang="ts">${line}</script>`);
  }
  return { code: out.toString(), map: out.generateMap({ hires: true, source: file, includeContent: true }), messages, weak, notes };
}

// ---- helpers without state ----

/** "label of updates": the property and, when its object has one, the `key` or `id` beside it. */
function propertyPlace(node, parent) {
  const name = node.key.name ?? node.key.value;
  const id = parent?.properties?.find((other) => other !== node && ['key', 'id', 'value'].includes(other.key?.name) && typeof other.value?.value === 'string');
  return id ? `${name} of ${id.value.value}` : String(name);
}

const isNumber = (node, value) => node?.type === 'Literal' && node.value === value;
const isOne = (test) => test?.type === 'BinaryExpression' && (test.operator === '===' || test.operator === '==') && isNumber(test.right, 1);
const isMany = (test) => test?.type === 'BinaryExpression' && ((['!==', '!=', '>'].includes(test.operator) && isNumber(test.right, 1)));
/** `${value}%` and nothing else: a share to read. */
const isPercent = (node) => node?.type === 'TemplateLiteral' && node.quasis.map((quasi) => quasi.value.cooked).join('') === '%';
const isFixed = (node) => node?.type === 'CallExpression' && node.callee.type === 'MemberExpression' && node.callee.property.name === 'toFixed';
const isIntl = (callee) => callee.type === 'MemberExpression' && callee.object.name === 'Intl';

const words = (parts) => parts.map((part) => part.type === 'text' ? part.text : part.type === 'choice' ? `${words(part.yes)} ${words(part.no)}` : part.type === 'tag' ? '' : '\u0001').join('');

function isTemplateText(flat) {
  const value = flat.replaceAll('\u0001', '');
  if (/^HK(CU|LM)\\|^data:|^url\(|^[A-Z]:\\/.test(value)) return false;
  if (/[<>=]["\w]|:\/\/|var\(|calc\(|^\s*[/#?&]|--\w|\bpx\b|\b(translate|rotate|scale|matrix|rgba?|hsla?|color-mix|repeat|minmax)\(|[{};]\s*$|\\\\/.test(value)) return false;
  if (/^[\w./:?&=#%@[\]-]+$/.test(flat.replaceAll('\u0001', '').trim()) && !/\s/.test(flat.trim())) return false;
  return true;
}

/** Nothing, or one or more whole sentences. */
const ownSentence = (list) => !list.length || (/^\s*[\p{Lu}“]/u.test(head(list)) && /[.!?…][”)]?\s*$/.test(tail(list)));
const head = (list) => list[0].type === 'text' ? list[0].text : list[0].type === 'choice' ? '' : '';
const tail = (list) => list.at(-1).type === 'text' ? list.at(-1).text : '';

function nameFrom(word) {
  const clean = (/^[A-Z0-9_]+$/.test(word) ? word.toLowerCase().replaceAll('_', '-') : word).replace(/[^A-Za-z0-9]+(.)?/g, (_, next) => (next ? next.toUpperCase() : ''));
  return /^[A-Za-z]/.test(clean) ? clean : 'value';
}

/** A placeholder's name: what the code calls the value. */
function nameOf(node) {
  switch (node?.type) {
    case 'Identifier':
      return nameFrom(node.name);
    case 'MemberExpression':
      return node.computed ? nameOf(node.object) : node.property.name === 'length' ? nameOf(node.object) : nameFrom(node.property.name ?? 'value');
    case 'CallExpression': {
      if (node.callee.type === 'MemberExpression' && ['toFixed', 'join', 'toLocaleString', 'toString', 'trim', 'map', 'filter', 'at', 'slice', 'replace', 'find'].includes(node.callee.property.name)) return nameOf(node.callee.object);
      const first = node.arguments.find((arg) => ['Identifier', 'MemberExpression', 'CallExpression'].includes(arg.type));
      return first ? nameOf(first) : nameOf(node.callee);
    }
    case 'LogicalExpression':
    case 'BinaryExpression':
      return node.left.type === 'Literal' ? nameOf(node.right) : nameOf(node.left);
    case 'ConditionalExpression':
      return node.consequent.type === 'Literal' ? nameOf(node.alternate) : nameOf(node.consequent);
    case 'ChainExpression':
    case 'TSNonNullExpression':
    case 'TSAsExpression':
    case 'UnaryExpression':
      return nameOf(node.expression ?? node.argument);
    default:
      return 'value';
  }
}

function patch(text, start, end, edits) {
  let out = '';
  let at = start;
  for (const edit of [...edits].sort((a, b) => a.start - b.start || a.end - b.end)) {
    if (edit.start < at) continue;
    out += text.slice(at, edit.start) + edit.text;
    at = edit.end;
  }
  return out + text.slice(at, end);
}

function lines(text) {
  const starts = [0];
  for (let at = text.indexOf('\n'); at >= 0; at = text.indexOf('\n', at + 1)) starts.push(at + 1);
  return (offset) => {
    let low = 0;
    let high = starts.length - 1;
    while (low < high) {
      const middle = (low + high + 1) >> 1;
      if (starts[middle] <= offset) low = middle;
      else high = middle - 1;
    }
    return low + 1;
  };
}
