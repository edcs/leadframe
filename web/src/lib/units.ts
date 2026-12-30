// Ported from KiCad: common/libeval/numeric_evaluator.cpp and common/libeval/grammar.lemon (NUMERIC_EVALUATOR), common/eda_units.cpp (EDA_UNIT_UTILS::UI::DoubleValueFromString, StringFromValue, removeTrailingZeros), common/string_utils.cpp (UIDouble2Str) and common/widgets/unit_binder.cpp (UNIT_BINDER::onKillFocus, GetDoubleValue: what a field does with what was typed) @ 97647cd
// Deliberate differences: the default units are millimetres and degrees, as Leadframe has no editor units. Where the evaluator fails, KiCad reads the text's leading number, or 0 when it has none, and the unit from two characters; here the whole text must be a number and a unit, else the value is refused. An expression with no number (`1;`, `x = 1`) is refused, where KiCad reads 0. Variables last for one value, where KiCad's field keeps them.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the value fields take and show.
import { toNm } from './frame';

export type ValueKind = 'length' | 'angle' | 'area' | 'number';
/** The unit a bare number is in. */
export type DefaultUnit = 'mm' | 'deg' | 'mm2';

/** The evaluator's units: unitless fields take SI prefixes. */
type EvalUnits = 'mm' | 'deg' | 'si';

/** A unit's size in millimetres. */
const MM_PER: Record<string, number> = {
  um: 0.001,
  mm: 1,
  cm: 10,
  in: 25.4,
  '"': 25.4,
  mil: 0.0254,
  thou: 0.0254,
};

const SI: Record<string, number> = {
  p: 1e-12,
  n: 1e-9,
  u: 1e-6,
  m: 1e-3,
  L: 1e-3,
  R: 1,
  F: 1,
  k: 1e3,
  K: 1e3,
  M: 1e6,
  G: 1e9,
  T: 1e12,
};

type Token =
  | { type: 'value' | 'unit'; value: number }
  | { type: 'var'; name: string }
  | { type: '+' | '-' | '*' | '/' | '(' | ')' | '=' | ';' | 'end' };

/** The longer of two units that start alike comes first. */
const UNITS = ['um', 'mm', 'cm', 'in', 'mil', 'thou'];

const isDigit = (c: string | undefined) => c !== undefined && c >= '0' && c <= '9';
const isAlnum = (c: string | undefined) => c !== undefined && /[A-Za-z0-9]/.test(c);

class Refused extends Error {}

function tokens(text: string, units: EvalUnits): Token[] {
  const out: Token[] = [];
  let pos = 0;

  const number = (): number => {
    let digits = '';
    let separator = false;
    let digit = false;
    let scale = 1;
    // An SI prefix stands for the point only between digits, as in "4k7".
    const isSeparator = (c: string | undefined) =>
      c === '.' ||
      c === ',' ||
      (units === 'si' && digit && c !== undefined && c in SI && isDigit(text[pos + 1]));
    do {
      const c = text[pos];
      if (isSeparator(c)) {
        if (separator) break;
        separator = true;
        if (c in SI) scale = SI[c];
        digits += '.';
      } else {
        digit = true;
        digits += c;
      }
      pos++;
    } while (isDigit(text[pos]) || isSeparator(text[pos]));
    return (parseFloat(digits) || 0) * scale;
  };

  /** The factor from a unit at `pos` to the default unit, zero for a unit of another kind,
   * or null when there is none. */
  const unit = (): number | null => {
    const c = text[pos];
    const inUnits = (mm: number) => (units === 'mm' ? mm : units === 'si' ? 1 : 0);
    if (c === '"') {
      pos++;
      return inUnits(25.4);
    }
    if (c === '°') {
      pos++;
      return units === 'mm' ? 0 : 1;
    }
    const name = UNITS.find((u) => text.startsWith(u, pos) && !isAlnum(text[pos + u.length]));
    if (name) {
      pos += name.length;
      return inUnits(MM_PER[name]);
    }
    if (units === 'si' && c in SI) {
      pos++;
      return SI[c];
    }
    return null;
  };

  while (pos < text.length) {
    const c = text[pos];
    if (c === ' ') {
      pos++;
      continue;
    }
    if (isDigit(c) || c === '.' || c === ',') {
      out.push({ type: 'value', value: number() });
      continue;
    }
    const factor = unit();
    if (factor !== null) {
      out.push({ type: 'unit', value: factor });
      continue;
    }
    if (/[A-Za-z]/.test(c)) {
      let end = pos + 1;
      while (isAlnum(text[end])) end++;
      out.push({ type: 'var', name: text.slice(pos, end) });
      pos = end;
      continue;
    }
    if (!'+-*/()=;'.includes(c)) throw new Refused();
    out.push({ type: c as '+' });
    pos++;
  }
  out.push({ type: 'end' });
  return out;
}

interface Term {
  value: number;
  /** An assignment has no value of its own. */
  valid: boolean;
}

/** How tightly each operator binds: a unit between + and *, as the grammar has it. */
const ADD = 1;
const UNIT = 2;
const MULTIPLY = 3;

/** The grammar: the result of the last statement, or null when there was none. */
function run(list: Token[], vars: Map<string, number>): number | null {
  let at = 0;
  let result: number | null = null;
  const peek = () => list[at];
  const next = () => list[at++];

  const expression = (binding: number): Term => {
    const first = next();
    let left: Term;
    if (first.type === 'value') left = { value: first.value, valid: true };
    else if (first.type === '-' || first.type === '+') {
      const operand = expression(UNIT);
      left = first.type === '-' ? { ...operand, value: -operand.value } : operand;
    } else if (first.type === '(') {
      left = expression(0);
      if (next().type !== ')') throw new Refused();
    } else if (first.type === 'var' && peek().type === '=') {
      next();
      const { value } = expression(0);
      vars.set(first.name, value);
      left = { value, valid: false };
    } else if (first.type === 'var') {
      const value = vars.get(first.name);
      if (value === undefined) throw new Refused();
      left = { value, valid: true };
    } else throw new Refused();

    for (;;) {
      const op = peek();
      if (op.type === 'unit' && binding <= UNIT) {
        next();
        left = { value: left.value * op.value, valid: left.valid };
      } else if ((op.type === '*' || op.type === '/') && binding <= MULTIPLY) {
        next();
        const right = expression(MULTIPLY + 1);
        if (op.type === '/' && right.value === 0) throw new Refused();
        const value = op.type === '*' ? left.value * right.value : left.value / right.value;
        left = { value, valid: right.valid };
      } else if ((op.type === '+' || op.type === '-') && binding <= ADD) {
        next();
        const right = expression(ADD + 1);
        const value = op.type === '+' ? left.value + right.value : left.value - right.value;
        left = { value, valid: right.valid };
      } else return left;
    }
  };

  while (peek().type !== 'end') {
    const term = expression(0);
    const end = next().type;
    if (end === 'end') return term.valid ? term.value : NaN;
    if (end !== ';') throw new Refused();
    result = NaN;
  }
  return result;
}

/** A number as `printf`'s `%.*f` gives it, with KiCad's trailing zeros taken off. */
const fixed = (v: number, places: number) => v.toFixed(places).replace(/\.?0+$/, '');

/** `NUMERIC_EVALUATOR::Process` and `Result`: the text's value as a string, or null for text
 * that is no expression. */
export function evaluate(
  text: string,
  units: EvalUnits,
  vars: Map<string, number> = new Map(),
): string | null {
  let value: number | null;
  try {
    value = run(tokens(text, units), vars);
  } catch (error) {
    if (error instanceof Refused) return null;
    throw error;
  }
  if (value === null) return '0';
  if (Number.isNaN(value)) return 'NaN';
  if (value !== 0 && Math.abs(value) <= 0.0001) return fixed(value, 16);
  return String(Number(value.toPrecision(10)));
}

/** `DoubleValueFromString`, for what the evaluator fails on: a number and a unit such as
 * `10 mils` or `100 µm`. */
function fromSuffix(text: string, kind: ValueKind): number | null {
  const match = /^\s*([+-]?(?:\d+(?:[.,]\d*)?|[.,]\d+))\s*(\D*?[2²]?)\s*$/.exec(text);
  if (!match) return null;
  const value = Number(match[1].replace(',', '.'));
  let unit = match[2].toLowerCase();
  if (kind === 'number') return unit === '' ? value : null;
  if (kind === 'angle') {
    if (['', '°', 'deg', 'degrees'].includes(unit)) return value;
    return unit === 'rad' || unit === 'radians' ? (value * 180) / Math.PI : null;
  }
  if (kind === 'area') unit = unit.replace(/[2²]$/, '');
  unit = unit.replace(/^[µμ]m$/, 'um').replace(/^(mils|th)$/, 'mil');
  // An ounce of copper is this thick, in mils.
  const mm = unit === '' ? 1 : unit === 'oz' ? 1.37 * MM_PER.mil : MM_PER[unit];
  if (mm === undefined) return null;
  // KiCad converts an area's number once for each dimension.
  return value * (kind === 'area' ? mm * mm : mm);
}

const evalUnits = (kind: ValueKind, unit: DefaultUnit): EvalUnits =>
  kind === 'number' ? 'si' : unit === 'deg' ? 'deg' : 'mm';

/** The value in millimetres, degrees or square millimetres, or null for text the field
 * refuses. Empty text is zero. */
export function parseValue(
  text: string,
  kind: ValueKind,
  defaultUnit: DefaultUnit,
): number | null {
  const result = evaluate(text, evalUnits(kind, defaultUnit));
  const value = result === null ? fromSuffix(text, kind) : Number(result);
  if (value === null || !Number.isFinite(value)) return null;
  // Lengths are whole nanometres. Adding zero drops a negative one.
  return (kind === 'length' ? toNm(value) : value) + 0;
}

/** The unit each kind of field is in. */
export const UNIT_OF: Record<ValueKind, DefaultUnit> = {
  length: 'mm',
  angle: 'deg',
  area: 'mm2',
  number: 'mm',
};

/** What a field does with its text on Enter or on losing the focus: an expression becomes its
 * result; anything else stays as typed. `value` is null when the text is refused. */
export function commitText(text: string, kind: ValueKind): { text: string; value: number | null } {
  const value = parseValue(text, kind, UNIT_OF[kind]);
  const result = evaluate(text, evalUnits(kind, UNIT_OF[kind]));
  const show = value !== null && result !== null && text !== '';
  return { text: show ? result : text, value };
}

/** A value as a dialog's field shows it, the unit being beside the field. */
export function formatNumber(v: number, kind: ValueKind): string {
  const value = (kind === 'length' ? toNm(v) : v) + 0;
  const text = fixed(value, kind === 'angle' ? 4 : 10);
  // A small value doesn't read as zero.
  if (value !== 0 && (text === '0' || text === '-0')) return fixed(value, 10);
  return text;
}

const LABEL: Record<ValueKind, string> = { length: ' mm', angle: '°', area: ' mm²', number: '' };

/** A value with its unit, as the panel shows it. */
export function formatValue(v: number, kind: ValueKind): string {
  return formatNumber(v, kind) + LABEL[kind];
}
