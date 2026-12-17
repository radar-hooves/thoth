#!/usr/bin/env node
/**
 * Fail when the frontend carries a craft defect none of the other gates can see.
 *
 * ESLint, svelte-check, stylelint and the type-checker all pass on UI that is
 * still wrong once a human looks at the rendered page: a card nested inside a
 * card, a side-tab accent border, gradient-text on a heading, decorative
 * grid/glow slop, text a user cannot read against its background, content that
 * overflows its box. Its sibling gate (check-ui-drift.mjs) catches UI that
 * hand-rolls what @poodle64/ui already ships; this one catches craft defects in
 * what the app DID compose.
 *
 * It shells out to `impeccable` (github.com/pbakaus/impeccable), an offline
 * anti-pattern detector — no LLM, no API key, no network — built for exactly
 * this: a fixed catalogue of tells mined from what AI-generated UI reliably
 * gets wrong.
 *
 * Static only: it is the pre-commit gate (`canonical-app-shape.md`), `pnpm lint:design`.
 *
 * Usage:  node scripts/check-design-craft.mjs [--json] [--baseline]
 * Exit:   0 clean · 1 new finding(s) · 2 could not run
 */

import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

// Anchor to the frontend package, not the process cwd. pre-commit runs its
// hooks from the repo root, but `pnpm lint:design` runs from the frontend — the
// script must resolve the same paths either way. The script lives at
// <frontend>/scripts/, so the frontend root is its parent.
//
// INSTALL_DIR is derived the same way its sibling gate derives it, and for the
// same reason: a full-stack app nests the frontend at `frontend/`, a Tauri
// desktop app's SvelteKit app IS the repo root, and a hardcoded nested path
// makes every desktop app hand-edit a factory file over one constant.
const FRONTEND_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const INSTALL_DIR = path.basename(FRONTEND_ROOT) === 'frontend' ? 'frontend' : '.';
const IMPECCABLE = path.join(FRONTEND_ROOT, 'node_modules/.bin/impeccable');
const STATIC_TARGET = path.join(FRONTEND_ROOT, 'src');
const BASELINE = path.join(FRONTEND_ROOT, '.design-craft-baseline.json');
// ---------------------------------------------------------------------------
// Advisory rules: reported below, but never failing the build and never
// entering the baseline. Roughly two thirds of what such a detector reports on
// a real app is noise, so a version without a hard/advisory split gets
// `--no-verify`'d within a week and then catches nothing — the split is what
// lets this gate survive contact with a real codebase.
//
// Two sources make a finding advisory:
//
//   1. impeccable's OWN `severity: "advisory"` flag (handled below) — the
//      detector already classes some tells as opt-in noise rather than
//      failures. That classification is honoured directly.
//
//   2. This set. It ships with the household-wide prose calls and nothing
//      else. The three below are conventions the household writes to on
//      purpose (dictated prose reaches the UI as-is), so they are a detector
//      disagreement with house style, not a UI defect — the same call every
//      app would otherwise re-derive alone.
//
// An app-measured false positive is added here with its reason and whether it
// is a taste call this app owns or a measured detector failure — a future
// editor needs to know which before deciding whether the entry still belongs.
// Do NOT copy another app's suppressions: a suppression argued on another
// app's measurements is an assumption here.
// ---------------------------------------------------------------------------
const ADVISORY_RULES = new Set(['em-dash-overuse', 'marketing-buzzword', 'aphoristic-cadence']);

if (!existsSync(IMPECCABLE)) {
	console.error(
		`impeccable not installed at ${path.relative(FRONTEND_ROOT, IMPECCABLE)} — run pnpm install in ${INSTALL_DIR} first.`
	);
	process.exit(2);
}

const args = process.argv.slice(2);
const unknownArgs = args.filter((arg) => arg !== '--json' && arg !== '--baseline');
if (unknownArgs.length) {
	console.error(`unknown argument(s): ${unknownArgs.join(' ')}`);
	console.error('usage: check-design-craft.mjs [--json] [--baseline]');
	process.exit(2);
}
const asJson = args.includes('--json');
const writeBaseline = args.includes('--baseline');

// ---------------------------------------------------------------------------
// Run impeccable and normalise its result.
//
// impeccable exits non-zero whenever it finds ANYTHING (advisory findings
// included) and 0 only on a clean scan — the opposite of the usual convention,
// and not a signal about whether the RUN succeeded. It also degrades silently:
// point it at an unreachable target and it can print an `Error:` line to
// stderr, exit 0, and hand back `[]` — exactly the shape of a genuinely clean
// scan. So the run's own exit code is not trusted at all; success is: the
// process spawned, stderr is empty, and stdout parses as a JSON array. Anything
// else is "could not run", never silently reported as clean.
// ---------------------------------------------------------------------------

// The palette sheet the backend serves (app.html's `/api/palette/stylesheet.css`)
// has no file for impeccable to read: it warns on stderr and scans on without it.
// That warning is the only stderr line the gate accepts; any other unreadable
// stylesheet still fails the run.
const PALETTE_STYLESHEET_WARNING =
	/^impeccable detect: could not read linked stylesheet \/api\/palette\/stylesheet\.css/;

function runImpeccable(cliArgs) {
	const result = spawnSync(IMPECCABLE, cliArgs, {
		encoding: 'utf8',
		maxBuffer: 1024 * 1024 * 20
	});
	if (result.error) {
		return { ok: false, message: `could not run impeccable: ${result.error.message}` };
	}
	const stderr = (result.stderr || '')
		.split('\n')
		.filter((line) => !PALETTE_STYLESHEET_WARNING.test(line))
		.join('\n')
		.trim();
	if (stderr) {
		return { ok: false, message: stderr };
	}
	let parsed;
	try {
		parsed = JSON.parse(result.stdout);
	} catch (err) {
		return { ok: false, message: `impeccable produced invalid JSON: ${err.message}` };
	}
	if (!Array.isArray(parsed)) {
		return {
			ok: false,
			message: 'impeccable produced an unexpected JSON shape (expected an array)'
		};
	}
	return { ok: true, findings: parsed };
}

const oneLine = (value, max = 180) => {
	const collapsed = String(value ?? '')
		.replace(/\s+/g, ' ')
		.trim();
	return collapsed.length > max ? `${collapsed.slice(0, max - 1)}…` : collapsed;
};

// ---------------------------------------------------------------------------
// Collect raw findings.
// ---------------------------------------------------------------------------

const res = runImpeccable(['detect', STATIC_TARGET, '--json']);
if (!res.ok) {
	console.error(`Static scan failed: ${res.message}`);
	process.exit(2);
}
const raw = res.findings.map((f) => ({ ...f, target: path.relative(FRONTEND_ROOT, f.file) }));

const normalised = raw.map((f) => ({
	rule: f.antipattern,
	target: f.target,
	detail: oneLine(f.snippet ? `${f.name} — ${f.snippet}` : f.name || f.description),
	// A finding is advisory if impeccable itself marks it so, or if this app has
	// argued the rule down (ADVISORY_RULES). Advisory findings are reported,
	// never fail, never baselined.
	advisory: f.severity === 'advisory' || ADVISORY_RULES.has(f.antipattern)
}));

const findings = normalised.filter((f) => !f.advisory);
const advisory = normalised.filter((f) => f.advisory);

// ---------------------------------------------------------------------------
// Baseline: gate on NEW findings, not on the backlog — same discipline as
// check-ui-drift.mjs, for the same reason. A gate that fails on the day it
// lands gets disabled within a week and then catches nothing forever.
//
// The key is `${rule}:${target}` — deliberately NOT line number or selector. A
// line number shifts on every unrelated edit above it; a selector churns on a
// class-name refactor. Either would make the gate re-flag a finding that never
// actually changed, which is how a baseline gate loses trust and gets
// `--no-verify`'d.
//
// Every key is `${rule}:${target}`; any other shape (a `live:` key from an
// older baseline) is ignored when gating and dropped by `--baseline`.
// ---------------------------------------------------------------------------

// Granularity limit, known and accepted rather than an oversight: this key is
// target-level, not instance-level, so a target already on the register for
// `nested-cards` can accumulate more instances of it invisibly. An
// instance-level key (selector, snippet) would churn on every cosmetic edit
// near a flagged element, which is exactly the noise a baseline exists to
// avoid. The trade is accepted because a craft defect class, unlike a missing
// composed component, is rarely fixed one instance at a time — it is fixed by
// revisiting the whole target. Re-open this if that stops being true.
function key(finding) {
	return `${finding.rule}:${finding.target}`;
}

function readBaselineKeys() {
	if (!existsSync(BASELINE)) return new Set();
	let parsed;
	try {
		parsed = JSON.parse(readFileSync(BASELINE, 'utf8'));
	} catch (err) {
		console.error(`${path.relative(FRONTEND_ROOT, BASELINE)} is not valid JSON: ${err.message}`);
		process.exit(2);
	}
	if (!Array.isArray(parsed)) {
		console.error(`${path.relative(FRONTEND_ROOT, BASELINE)} does not contain a JSON array.`);
		process.exit(2);
	}
	return new Set(parsed);
}

const known = new Set([...readBaselineKeys()].filter((k) => !k.startsWith('live:')));

if (writeBaseline) {
	const keys = [...new Set(findings.map(key))].sort();
	writeFileSync(BASELINE, `${JSON.stringify(keys, null, 2)}\n`);
	console.log(
		`Baseline written: ${keys.length} known finding(s) in ${path.relative(FRONTEND_ROOT, BASELINE)}`
	);
	process.exit(0);
}

const fresh = findings.filter((f) => !known.has(key(f)));
const fixed = [...known].filter((k) => !findings.some((f) => key(f) === k));

if (asJson) {
	console.log(
		JSON.stringify(
			{ fresh, grandfathered: findings.length - fresh.length, fixed, advisory },
			null,
			2
		)
	);
	process.exit(fresh.length ? 1 : 0);
}

for (const f of fresh) console.error(`${f.target}\n  [${f.rule}] ${f.detail}`);
if (fresh.length) {
	console.error(`\n${fresh.length} NEW design-craft finding(s).`);
	console.error(
		'Fix it, or if it is a false positive for this app, argue the case and add it to ADVISORY_RULES with a reason.'
	);
} else {
	console.log(`No new design-craft findings. (${known.size} known, grandfathered.)`);
}
if (fixed.length) {
	console.log(`\n${fixed.length} baseline finding(s) fixed — rerun with --baseline to bank it:`);
	for (const k of fixed) console.log(`  ${k}`);
}
if (advisory.length) {
	console.log(
		`\nFYI — ${advisory.length} advisory finding(s) (reported, never failing, never baselined):`
	);
	for (const f of advisory) console.log(`  ${f.target} [${f.rule}] ${f.detail}`);
}

process.exit(fresh.length ? 1 : 0);
