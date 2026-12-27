'use strict';

/*
 * Words from programming that a speech model tends to write as ordinary words
 * or in the wrong case. Everything here is unmistakable: no term is also an
 * everyday word, so "react", "rust", "go" and "swift" are left out on purpose.
 *
 * `heard` lists other ways the term comes out. The term's own words, joined or
 * apart ("type script"), are always covered. `heardInCode` is for phrases that
 * mean something else in normal talk ("my sequel") and counts only while a
 * coding app is in front.
 */
function word(term, heard = [], heardInCode = []) {
  return Object.freeze({
    term,
    heard: Object.freeze(heard),
    heardInCode: Object.freeze(heardInCode),
  });
}

const CODING_WORDS = Object.freeze([
  // Languages and formats
  word('JavaScript', ['java script']),
  word('TypeScript', ['type script']),
  word('HTML', ['h t m l']),
  word('CSS', ['c s s']),
  word('JSON', ['jay son', 'j son', 'j s o n']),
  word('YAML', ['yam l', 'y a m l']),
  word('SQL', ['s q l']),
  word('GraphQL', ['graph q l', 'graph ql']),
  word('C++', ['c plus plus']),
  word('C#', [], ['c sharp']),
  word('PHP', ['p h p']),
  word('regex', ['reg ex']),
  // Tools and editors
  word('GitHub', ['git hub', 'get hub']),
  word('GitLab', ['git lab']),
  word('VS Code', ['v s code', 'vs code', 'vscode']),
  word('IntelliJ', ['intelli j', 'intelly j']),
  word('npm', ['n p m']),
  word('pnpm', ['p n p m']),
  word('ESLint', ['es lint', 'e s lint']),
  word('Webpack', [], ['web pack']),
  word('PowerShell', ['power shell']),
  word('WebSocket', ['web socket']),
  word('localhost', [], ['local host']),
  word('kubectl', ['cube control', 'kube control', 'cube c t l', 'kube c t l']),
  word('Kubernetes', ['cooper netties', 'cuber netties', 'kuber netes', 'cubernetes']),
  word('nginx', [], ['engine x', 'engine ex']),
  // Frameworks and libraries
  word('Node.js', ['node js', 'node j s', 'node dot js']),
  word('Next.js', ['next js', 'next j s', 'next dot js']),
  word('Vue.js', ['view js', 'vue js', 'view dot js', 'vue dot js']),
  word('Three.js', ['three js', 'three j s', 'three dot js']),
  word('FastAPI', ['fast a p i', 'fast api']),
  word('Tailwind CSS', ['tail wind css', 'tailwind c s s']),
  word('PyTorch', ['pie torch', 'pi torch', 'py torch']),
  word('NumPy', ['num pie', 'num pi', 'numb pie', 'num py']),
  word('TensorFlow', ['tensor flow']),
  word('OpenAI', ['open a i', 'open ai']),
  // Data and services
  word('PostgreSQL', ['postgres q l', 'post gres q l', 'postgre sql']),
  word('Postgres', ['post gres', 'post gress']),
  word('MySQL', ['my s q l', 'my sql'], ['my sequel']),
  word('SQLite', ['sequel lite', 'sequel light', 's q lite', 'sql lite']),
  word('MongoDB', ['mongo d b', 'mongo db']),
  word('Redis', ['reddis'], ['red is']),
  word('Supabase', ['supa base'], ['super base']),
  word('Firebase', [], ['fire base']),
  word('OAuth', ['o auth', 'oh auth']),
  word('API', ['a p i']),
  word('APIs', ['a p is', 'a p i s']),
  word('REST API', ['rest api', 'rest a p i']),
  word('SSH', ['s s h']),
  word('SDK', ['s d k']),
  word('CLI', ['c l i']),
]);

const TERMINALS = new Set([
  'windowsterminal.exe', 'cmd.exe', 'powershell.exe', 'pwsh.exe', 'wezterm-gui.exe', 'alacritty.exe',
]);
const EDITORS = new Set([
  'code.exe', 'cursor.exe', 'windsurf.exe', 'devenv.exe', 'idea64.exe', 'pycharm64.exe',
  'webstorm64.exe', 'rider64.exe', 'zed.exe', 'sublime_text.exe',
]);

module.exports = { CODING_WORDS, EDITORS, TERMINALS };
