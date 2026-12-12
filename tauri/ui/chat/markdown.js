'use strict';
// Markdown for chat replies: a small, safe subset written for OpenWises
// Desktop. Every piece of text is escaped; only the tags produced here reach
// the page (no raw HTML from the model). Fenced code gets a light syntax
// colouring and a copy button. Exposed as window.owMarkdown.
(function (root) {
  const esc = s => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

  // ------------------------------------------------------------ syntax colouring
  const KW = {
    js: 'async await break case catch class const continue debugger default delete do else export extends false finally for from function if import in instanceof let new null of return static super switch this throw true try typeof undefined var void while with yield interface type enum implements readonly',
    py: 'and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield self',
    rs: 'as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while Some None Ok Err',
    go: 'break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var nil true false',
    sh: 'if then else elif fi for in do done while until case esac function return local export set unset echo exit cd',
    c: 'auto break case char const continue default do double else enum extern float for goto if int long register return short signed sizeof static struct switch typedef union unsigned void volatile while class public private protected new delete this true false null nullptr bool string import package throws',
    sql: 'select from where insert into values update set delete create table index drop alter join left right inner outer on group by order having limit as and or not null is in like primary key'
  };
  const ALIAS = { javascript: 'js', ts: 'js', typescript: 'js', jsx: 'js', tsx: 'js', json: 'js', python: 'py', rust: 'rs', golang: 'go', bash: 'sh', shell: 'sh', zsh: 'sh', console: 'sh', cpp: 'c', 'c++': 'c', java: 'c', cs: 'c', csharp: 'c', kotlin: 'c', swift: 'c', h: 'c' };
  const SETS = {};
  for (const k of Object.keys(KW)) SETS[k] = new Set(KW[k].split(' '));

  function highlight(code, lang) {
    const l = ALIAS[(lang || '').toLowerCase()] || (lang || '').toLowerCase();
    const kw = SETS[l];
    if (!kw) return esc(code);
    const hashComment = l === 'py' || l === 'sh';
    const sqlish = l === 'sql';
    let out = '', i = 0;
    const n = code.length;
    const span = (cls, s) => '<span class="tok-' + cls + '">' + esc(s) + '</span>';
    while (i < n) {
      const c = code[i], rest = code.slice(i, i + 3);
      if ((c === '/' && code[i + 1] === '/' && !hashComment && !sqlish) || (c === '#' && hashComment) || (sqlish && c === '-' && code[i + 1] === '-')) {
        let j = code.indexOf('\n', i); if (j < 0) j = n;
        out += span('c', code.slice(i, j)); i = j; continue;
      }
      if (c === '/' && code[i + 1] === '*' && !hashComment) {
        let j = code.indexOf('*/', i + 2); j = j < 0 ? n : j + 2;
        out += span('c', code.slice(i, j)); i = j; continue;
      }
      if (rest === '"""' || rest === "'''") {
        let j = code.indexOf(rest, i + 3); j = j < 0 ? n : j + 3;
        out += span('s', code.slice(i, j)); i = j; continue;
      }
      if (c === '"' || c === "'" || c === '`') {
        let j = i + 1;
        while (j < n && code[j] !== c && !(code[j] === '\n' && c !== '`')) j += code[j] === '\\' ? 2 : 1;
        j = Math.min(n, j + 1);
        out += span('s', code.slice(i, j)); i = j; continue;
      }
      if (/[0-9]/.test(c) && !/[A-Za-z_]/.test(code[i - 1] || '')) {
        const m = /^(0x[0-9a-fA-F_]+|[0-9][0-9_]*(\.[0-9_]+)?([eE][+-]?[0-9]+)?)/.exec(code.slice(i));
        out += span('n', m[0]); i += m[0].length; continue;
      }
      if (/[A-Za-z_$]/.test(c)) {
        const m = /^[A-Za-z_$][A-Za-z0-9_$]*/.exec(code.slice(i));
        const w = m[0];
        if (kw.has(sqlish ? w.toLowerCase() : w)) out += span('k', w);
        else if (code[i + w.length] === '(') out += span('f', w);
        else out += esc(w);
        i += w.length; continue;
      }
      out += esc(c); i++;
    }
    return out;
  }

  // ------------------------------------------------------------ inline
  function safeUrl(u) {
    return /^(https?:\/\/|mailto:)[^\s]+$/i.test(u) ? u : '';
  }
  function inline(src) {
    // Code spans first (their content is literal), then the rest.
    const parts = [];
    let s = String(src);
    const codeRe = /(`+)([\s\S]*?[^`])\1(?!`)/;
    while (s.length) {
      const m = codeRe.exec(s);
      if (!m) { parts.push(rich(s)); break; }
      parts.push(rich(s.slice(0, m.index)));
      parts.push('<code>' + esc(m[2].replace(/^ (.*) $/, '$1')) + '</code>');
      s = s.slice(m.index + m[0].length);
    }
    return parts.join('');
  }
  function rich(s) {
    let h = esc(s);
    // Links [text](url) and bare URLs.
    h = h.replace(/\[([^\]\n]{1,400})\]\(([^)\s]{1,2000})\)/g, (all, text, url) => {
      const u = safeUrl(url.replace(/&amp;/g, '&'));
      return u ? '<a href="#" data-href="' + esc(u) + '" title="' + esc(u) + '">' + text + '</a>' : all;
    });
    h = h.replace(/(^|[\s(（])(https?:\/\/[^\s<>()（）]+[^\s<>()（）.,;:!?。，；：！？'"])/g, (all, pre, url) => pre + '<a href="#" data-href="' + url + '" title="' + url + '">' + url + '</a>');
    h = h.replace(/\*\*([^*\n][\s\S]*?)\*\*/g, '<strong>$1</strong>').replace(/__([^_\n][\s\S]*?)__/g, '<strong>$1</strong>');
    h = h.replace(/(^|[^*\w])\*([^*\s][^*\n]*?)\*(?!\*)/g, '$1<em>$2</em>').replace(/(^|[^_\w])_([^_\s][^_\n]*?)_(?![_\w])/g, '$1<em>$2</em>');
    h = h.replace(/~~([^~\n]+)~~/g, '<del>$1</del>');
    return h;
  }

  // ------------------------------------------------------------ blocks
  function render(md) {
    const lines = String(md || '').replace(/\r\n?/g, '\n').split('\n');
    const out = [];
    let i = 0;
    const isFence = l => /^\s{0,3}(```+|~~~+)/.exec(l);
    const isHr = l => /^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(l);
    const listItem = l => /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/.exec(l);
    const isTableSep = l => /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(l);
    const cells = l => l.trim().replace(/^\|/, '').replace(/\|$/, '').split(/(?<!\\)\|/).map(c => c.trim().replace(/\\\|/g, '|'));

    while (i < lines.length) {
      const line = lines[i];
      const f = isFence(line);
      if (f) {
        const fence = f[1], lang = line.slice(line.indexOf(fence) + fence.length).trim().split(/\s+/)[0] || '';
        const body = [];
        i++;
        while (i < lines.length && !new RegExp('^\\s{0,3}' + fence[0] + '{' + fence.length + ',}\\s*$').test(lines[i])) body.push(lines[i++]);
        i++;
        const code = body.join('\n');
        out.push('<div class="md-code"><div class="md-code-head"><span>' + esc(lang || 'text') + '</span><button type="button" class="md-copy" data-copy-code></button></div><pre><code>' + highlight(code, lang) + '</code></pre></div>');
        continue;
      }
      if (!line.trim()) { i++; continue; }
      const h = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line);
      if (h) { const lv = Math.min(6, h[1].length + 1); out.push('<h' + lv + '>' + inline(h[2]) + '</h' + lv + '>'); i++; continue; }
      if (isHr(line)) { out.push('<hr>'); i++; continue; }
      if (/^\s{0,3}>/.test(line)) {
        const q = [];
        while (i < lines.length && /^\s{0,3}>/.test(lines[i])) q.push(lines[i++].replace(/^\s{0,3}>\s?/, ''));
        out.push('<blockquote>' + render(q.join('\n')) + '</blockquote>');
        continue;
      }
      if (line.includes('|') && i + 1 < lines.length && isTableSep(lines[i + 1])) {
        const head = cells(line);
        const aligns = cells(lines[i + 1]).map(c => (c.startsWith(':') && c.endsWith(':') ? 'center' : c.endsWith(':') ? 'right' : ''));
        i += 2;
        const rows = [];
        while (i < lines.length && lines[i].includes('|') && lines[i].trim()) rows.push(cells(lines[i++]));
        const td = (tag, c, k) => '<' + tag + (aligns[k] ? ' style="text-align:' + aligns[k] + '"' : '') + '>' + inline(c) + '</' + tag + '>';
        out.push('<div class="md-table"><table><thead><tr>' + head.map((c, k) => td('th', c, k)).join('') + '</tr></thead><tbody>' +
          rows.map(r => '<tr>' + head.map((_, k) => td('td', r[k] || '', k)).join('') + '</tr>').join('') + '</tbody></table></div>');
        continue;
      }
      if (listItem(line)) {
        out.push(renderList(lines, i, n => { i = n; }));
        continue;
      }
      // Paragraph: until a blank line or another block.
      const p = [];
      while (i < lines.length && lines[i].trim() && !isFence(lines[i]) && !/^\s{0,3}(#{1,6}\s|>)/.test(lines[i]) && !(p.length && listItem(lines[i])) && !isHr(lines[i])) p.push(lines[i++]);
      out.push('<p>' + p.map(inline).join('<br>') + '</p>');
    }
    return out.join('');

    function renderList(ls, start, setI) {
      const first = listItem(ls[start]);
      const indent = first[1].length;
      const ordered = /\d/.test(first[2]);
      const startNum = ordered ? parseInt(first[2], 10) : 1;
      const items = [];
      let j = start;
      while (j < ls.length) {
        const m = listItem(ls[j]);
        if (m && m[1].length === indent && /\d/.test(m[2]) === ordered) {
          items.push([m[3]]); j++;
          continue;
        }
        if (!ls[j].trim()) {
          // A blank line ends the list unless the next line continues it.
          const nx = ls[j + 1];
          if (nx !== undefined && (listItem(nx) || /^\s{2,}\S/.test(nx)) && (listItem(nx) ? listItem(nx)[1].length >= indent : true)) { items.length && items[items.length - 1].push(''); j++; continue; }
          break;
        }
        const indentNow = /^(\s*)/.exec(ls[j])[1].length;
        if (indentNow > indent && items.length) { items[items.length - 1].push(ls[j].slice(Math.min(indentNow, indent + 4))); j++; continue; }
        if (m && m[1].length < indent) break;
        if (items.length && !m && indentNow <= indent && !isFence(ls[j])) { items[items.length - 1][0] += '\n' + ls[j].trim(); j++; continue; }
        break;
      }
      setI(j);
      const tag = ordered ? 'ol' : 'ul';
      const attr = ordered && startNum !== 1 ? ' start="' + startNum + '"' : '';
      return '<' + tag + attr + '>' + items.map(it => {
        const [headLine, ...more] = it;
        let task = '';
        let text = headLine;
        const t = /^\[([ xX])\]\s+(.*)$/s.exec(text);
        if (t) { task = '<input type="checkbox" disabled' + (t[1] !== ' ' ? ' checked' : '') + '> '; text = t[2]; }
        const sub = more.join('\n').trim();
        return '<li>' + task + inline(text).replace(/\n/g, '<br>') + (sub ? render(sub) : '') + '</li>';
      }).join('') + '</' + tag + '>';
    }
  }

  const api = { render, highlight, escape: esc };
  if (typeof module === 'object' && module.exports) module.exports = api; else root.owMarkdown = api;
})(typeof window !== 'undefined' ? window : globalThis);
