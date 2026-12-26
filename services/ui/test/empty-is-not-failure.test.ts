import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

/**
 * A view that can say "there is nothing" must be able to say "we could not ask".
 *
 * Every list here took `data = []` from its query, so a failed request rendered as an
 * empty list -- and an empty list is a statement of fact. The access list told a
 * researcher "You have not submitted any access requests" whenever the gateway was
 * unreachable, which is a confident sentence and a false one.
 *
 * There are no rendering tests in this project; every test is on src/lib. That is why
 * this class of defect survived, and why this one reads the source instead. It is the
 * same shape as the hidden-key guard in check-i18n.mjs: not a test of behaviour, a test
 * that a mistake we have already made once cannot come back unnoticed.
 */
/**
 * Whether this file reads the failure of a *query*, rather than merely having something
 * named error in it.
 *
 * An earlier version asked whether the word "error" appeared and was used. Two files
 * passed on a local `const [error, setError] = useState` holding a form message, which
 * has nothing to do with whether the request came back. A guard that passes for the
 * wrong reason is worse than no guard, so this looks only where the answer can be:
 * inside the destructuring of a useQuery call, or on the object one was assigned to.
 */
function readsQueryFailure(text: string): boolean {
  // const { data, isError } = useQuery(...)   /   const { data, error } = useQuery(...)
  for (const m of text.matchAll(/const\s*\{([^}]*)\}\s*=\s*useQuery\(/g)) {
    if (/\bisError\b|\berror\b/.test(m[1])) return true;
  }
  // const q = useQuery(...)  ... q.isError
  for (const m of text.matchAll(/const\s+(\w+)\s*=\s*useQuery\(/g)) {
    if (new RegExp(`\\b${m[1]}\\.(isError|error)\\b`).test(text)) return true;
  }
  // a failure passed in as a prop, or handed to <LoadFailedNote failed={...} />
  return /failed[?]?:\s*boolean|LoadFailedNote/.test(text);
}

const DIRS = ['src/pages', 'src/components'];

// Views whose "empty" has nothing to do with a request: a spreadsheet the user picked
// that parsed to no rows, and a dialog with no query at all. Named rather than pattern-
// matched, so adding one is a decision.
const NOT_FROM_A_REQUEST = new Set(['src/components/CreateProjectDialog.tsx']);

function sources(): Array<[string, string]> {
  const out: Array<[string, string]> = [];
  for (const dir of DIRS) {
    for (const name of readdirSync(dir)) {
      if (!name.endsWith('.tsx')) continue;
      const path = join(dir, name);
      out.push([path, readFileSync(path, 'utf8')]);
    }
  }
  return out;
}

describe('an empty list is not a failed one', () => {
  it('every view with a query-driven empty state can also report failure', () => {
    const offenders: string[] = [];
    for (const [path, text] of sources()) {
      if (NOT_FROM_A_REQUEST.has(path)) continue;
      const hasQuery = /useQuery\(/.test(text);
      const defaultsToEmpty = /=\s*\[\]|\?\?\s*\[\]/.test(text);
      const saysEmpty = /length === 0|!\w+\.length|data-testid="[\w-]*empty/.test(text);
      const reportsFailure = readsQueryFailure(text);
      if (hasQuery && defaultsToEmpty && saysEmpty && !reportsFailure) {
        offenders.push(path);
      }
    }
    expect(offenders).toEqual([]);
  });

  it('the allowlist names only files that exist and really have no query', () => {
    const byPath = new Map(sources());
    for (const path of NOT_FROM_A_REQUEST) {
      const text = byPath.get(path);
      expect(text, `${path} is on the allowlist but not in the tree`).toBeTypeOf('string');
      expect(/useQuery\(/.test(text!), `${path} has a query after all`).toBe(false);
    }
  });
});
