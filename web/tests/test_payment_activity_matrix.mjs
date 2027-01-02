import { spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { backendMatrix } from './payment_activity_matrix.mjs';
import { screenBackendChecks, screenMatrix } from './payment_activity_screen_matrix.mjs';
import { reviewMatrix } from './payment_activity_review_matrix.mjs';

const STATES = ['D', 'Q', 'S', 'I', 'B', 'U', 'P', 'X', 'F', 'Y', 'L'];
const FIXTURE = 'backend::faucet_rocket_send_tests::payment_matrix_fixture::activity_table_bridge';
const PREFIX = 'PAYMATRIX ';

function readCells(path) {
  const rows = [];
  let reading = false;
  for (const line of readFileSync(path, 'utf8').split(/\r?\n/)) {
    if (!line.startsWith('|')) {
      reading = false;
      continue;
    }
    const [event, ...entries] = line.split('|').slice(1, -1).map(part => part.trim());
    if (event === 'Event') {
      reading = entries.join(',') === STATES.join(',');
      if (!reading) throw new Error('The lifecycle table state columns changed.');
      continue;
    }
    if (!reading || event === '---') continue;
    if (entries.length !== STATES.length || entries.some(cell => !cell)) throw new Error('Incomplete lifecycle row.');
    rows.push({ event, entries });
  }
  if (rows.length !== 31 || new Set(rows.map(row => row.event)).size !== 31) {
    throw new Error(`Expected 31 unique events, found ${rows.length}.`);
  }
  return rows.flatMap(({ event, entries }, eventIndex) =>
    STATES.map((state, index) => ({ event, eventIndex, state, expected: entries[index] })));
}

function readReviewCases(path) {
  const cases = [];
  let reading = false;
  for (const line of readFileSync(path, 'utf8').split(/\r?\n/)) {
    if (!line.startsWith('|')) {
      reading = false;
      continue;
    }
    const [name, json] = line.split('|').slice(1, -1).map(part => part.trim());
    if (name === 'Case') {
      reading = json === 'Expected observation';
    } else if (reading && name !== '---') {
      const data = /^`(.*)`$/.exec(json)?.[1] ?? (json?.startsWith('{') ? json : null);
      if (!data || cases.some(entry => entry.case === name)) throw new Error(`Invalid review row "${name}".`);
      cases.push({ case: name.replace(/^`|`$/g, ''), expected: JSON.parse(data) });
    }
  }
  if (!cases.length) throw new Error('No review observations in the table.');
  return cases;
}

export function startFixture(path, fixture = FIXTURE) {
  const child = spawn(path, [fixture, '--ignored', '--exact', '--nocapture'], {
    stdio: ['pipe', 'pipe', 'inherit'],
    env: { ...process.env, GOOSE_ACTIVITY_MATRIX_BRIDGE: '1' },
    windowsHide: true,
  });
  const waiting = new Map();
  let next = 0;
  let stopped;
  const finish = new Promise(resolve => { stopped = resolve; });
  const fail = error => {
    for (const { reject, timer } of waiting.values()) {
      clearTimeout(timer);
      reject(error);
    }
    waiting.clear();
  };
  child.on('error', error => {
    fail(error);
    stopped({ error });
  });
  child.on('exit', (code, signal) => {
    fail(new Error(`Fixture exited with code ${code} and signal ${signal}.`));
    stopped({ code, signal });
  });
  child.stdin.on('error', fail);
  createInterface({ input: child.stdout }).on('line', line => {
    const start = line.indexOf(PREFIX);
    if (start < 0) return;
    try {
      const reply = JSON.parse(line.slice(start + PREFIX.length));
      const entry = waiting.get(reply.id);
      if (!entry) throw new Error('Fixture replied to an unknown request.');
      waiting.delete(reply.id);
      clearTimeout(entry.timer);
      if (reply.ok) entry.resolve(reply.result);
      else entry.reject(new Error(reply.error));
    } catch (error) {
      fail(error);
    }
  });
  function bridge(op, fields = {}) {
    return new Promise((resolve, reject) => {
      const id = ++next;
      const timer = setTimeout(() => {
        waiting.delete(id);
        reject(new Error(`Fixture timed out during ${op}.`));
      }, 30_000);
      waiting.set(id, { resolve, reject, timer });
      child.stdin.write(JSON.stringify({ ...fields, id, op }) + '\n');
    });
  }
  return {
    bridge,
    async close() {
      if (child.exitCode === null && child.signalCode === null && child.stdin.writable) {
        try {
          await bridge('quit');
        } finally {
          child.stdin.end();
        }
      }
      const { code, signal, error } = await finish;
      if (error) throw error;
      if (code !== 0) throw new Error(`Fixture exited with code ${code} and signal ${signal}.`);
    },
  };
}

const [tablePath, fixturePath, ...options] = process.argv.slice(2);
if (!tablePath || !fixturePath) {
  throw new Error('Usage: node web/tests/test_payment_activity_matrix.mjs <states.md> <goose-wallet-app libtest executable>');
}
const historicalMode = options.includes('--historical');
const reviewOnly = options.includes('--review-only') || historicalMode;
const fixtureName = historicalMode ? 'backend::historical_activity_matrix::payment_matrix_fixture::activity_table_bridge' : FIXTURE;
const caseFilter = options.find(option => option.startsWith('--case='))?.slice(7);
const cellFilter = options.find(option => option.startsWith('--cell='))?.slice(7);
const cases = cellFilter ? [] : readReviewCases(tablePath).filter(entry => !caseFilter || entry.case === caseFilter);
if (!cases.length && !cellFilter) throw new Error('No matching review case.');
const cells = reviewOnly ? [] : readCells(tablePath)
  .filter(cell => !cellFilter || `${cell.eventIndex}:${cell.state}` === cellFilter);
if (cellFilter && cells.length !== 1) throw new Error('No matching lifecycle cell.');
const resultKey = cell => `${cell.event}/${cell.state}`;
const describe = value => typeof value === 'string' ? value : JSON.stringify(value);
const fixture = startFixture(fixturePath, fixtureName);
let screenResults = [];
let backendResults = { results: [], supplemental: [] };
let screenChecks = [];
let reviewResults;
try {
  if (!reviewOnly) {
    screenResults = await screenMatrix({ cells: cells.filter(cell => cell.eventIndex < 12) });
    backendResults = await backendMatrix({ bridge: fixture.bridge, cells: cells.filter(cell => cell.eventIndex >= 12), includeSupplemental: !cellFilter });
    if (!cellFilter) screenChecks = await screenBackendChecks({ bridge: fixture.bridge });
  }
  reviewResults = cases.length
    ? await reviewMatrix({ bridge: fixture.bridge, cases, historical: historicalMode, requireAll: !caseFilter })
    : [];
} finally {
  await fixture.close();
}
const results = new Map();
for (const result of [...screenResults, ...backendResults.results]) {
  const key = resultKey(result);
  if (results.has(key)) throw new Error(`The test tried to count ${key} twice.`);
  results.set(key, result);
}
let passed = 0, mismatched = 0, unexercised = 0;
for (const cell of cells) {
  const result = results.get(resultKey(cell));
  if (result?.pass === true) {
    passed++;
  } else if (result?.pass === false) {
    mismatched++;
    console.error(`MISMATCH ${cell.state} / ${cell.event} | expected ${cell.expected} | observed ${describe(result.observed)}`);
  } else {
    unexercised++;
    console.error(`UNEXERCISED ${cell.state} / ${cell.event} | ${result?.observed ?? 'no result'}`);
  }
}
const historical = [...(backendResults.supplemental ?? []), ...screenChecks];
for (const result of historical) {
  if (!result.pass) console.error(`HISTORICAL ${result.name} | observed ${describe(result.observed)}`);
}
const historicalPassed = historical.filter(result => result.pass).length;
for (const result of reviewResults) {
  if (!result.pass || historicalMode) console.log(`REVIEW ${result.case} | expected ${describe(result.expected)} | observed ${describe(result.observed)}`);
}
const reviewPassed = reviewResults.filter(result => result.pass).length;
if (!reviewOnly) {
  console.log(`Payment lifecycle: ${passed}/${cells.length} cells passed, ${mismatched} mismatched, ${unexercised} unexercised.`);
  console.log(`Prior regression checks: ${historicalPassed}/${historical.length} passed.`);
}
console.log(`Review observations: ${reviewPassed}/${reviewResults.length} passed.`);
process.exitCode = mismatched || unexercised || historicalPassed !== historical.length || reviewPassed !== reviewResults.length ? 1 : 0;
