// Ported from KiCad: qa/tests/common/libeval/test_numeric_evaluator.cpp @ 97647cd
// Deliberate differences: each case runs on its own variables. The degree sign's case also checks the value, which KiCad leaves commented out.
// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';

import { commitText, evaluate, formatNumber, formatValue, parseValue } from './units';

const length = (text: string) => parseValue(text, 'length', 'mm');
const angle = (text: string) => parseValue(text, 'angle', 'deg');

describe('NumericEvaluator', () => {
  it('Basic', () => {
    expect(evaluate('1', 'mm')).toBe('1');
  });

  it('SetVar', () => {
    const vars = new Map([['MoL', 42]]);
    expect(evaluate('1 + MoL', 'mm', vars)).toBe('43');
    vars.set('MoL', 422);
    expect(evaluate('1 + MoL', 'mm', vars)).toBe('423');
    vars.set('piish', 3.1);
    expect(evaluate('1 + MoL + piish', 'mm', vars)).toBe('426.1');
    vars.clear();
    expect(evaluate('1 + MoL', 'mm', vars)).toBeNull();
  });

  it.each([
    ['', '0'],
    ['1', '1'],
    ['1.5', '1.5'],
    ['1,5', '1.5'],
    ['1;', 'NaN'],
    ['1mm', '1'],
    ['1in', '25.4'],
    ['1 in', '25.4'],
    ['1+2', '3'],
    ['1 + 10mm + 1" + 1.5in + 500mil', '87.2'],
    ['   1 +     2    ', '3'],
    ['1.5 + 0.2 + .1', '1.8'],
    ['3 - 10', '-7'],
    ['1 + 2 + 10 + 1000.05', '1013.05'],
    ['1 + 2 - 4 * 20 / 2', '-37'],
    ['(1)', '1'],
    ['-(1 + (2 - 4)) * 20.8 / 2', '10.4'],
    ['+2 - 1', '1'],
    ['x = 1; 1 + x', '2'],
    ['x = 1; y = 2; 10 + x - y', '9'],
  ])('Results: %j is %s', (input, result) => {
    expect(evaluate(input, 'mm')).toBe(result);
  });

  it('UnicodeDegree', () => {
    expect(evaluate('1\u00B0', 'deg')).toBe('1');
  });

  it.each([
    '1+',
    '*2 + 1',
    '1 2',
    '(1)(2)',
    '1 $ 2',
    '(1 + 2',
    '1 + 2)',
    'sdfsdf sdfsd',
    '1 / 0',
    '1 + unknown',
    ';',
    ';1',
    ';1;',
  ])('ResultsInvalid: %j', (input) => {
    expect(evaluate(input, 'mm')).toBeNull();
  });

  it('binds as the grammar says: * and / before a unit, a unit before + and -', () => {
    expect(evaluate('2*3in', 'mm')).toBe('152.4');
    expect(evaluate('1 + 2in', 'mm')).toBe('51.8');
    expect(evaluate('6/-2*3', 'mm')).toBe('-1');
  });
});

describe('what a field takes', () => {
  it('suffixes_follow_kicad', () => {
    expect(length('0.1in')).toBe(2.54);
    for (const text of ['10mil', '10 mils', '10th', '10 thou', '10 MILS']) {
      expect(length(text), text).toBe(0.254);
    }
    for (const text of ['100um', '100 µm', '100 μm']) expect(length(text), text).toBe(0.1);
    expect(length('2*0.635')).toBe(1.27);
    expect(length('1,5')).toBe(1.5);
    expect(length('1cm')).toBe(10);
    expect(length('1"')).toBe(25.4);
    expect(length('-0.5 mm')).toBe(-0.5);
    expect(length('')).toBe(0);
    expect(length('-0')).toBe(0);
  });

  it('angles_take_a_degree_sign_and_expressions', () => {
    expect(angle('45°')).toBe(45);
    expect(angle('45 deg')).toBe(45);
    expect(angle('90/2')).toBe(45);
    expect(angle('-(30+15)°')).toBe(-45);
    expect(angle('1,5')).toBe(1.5);
    expect(angle('1rad')).toBeCloseTo(57.29578, 4);
  });

  it('gives a unit of another kind no size, as KiCad does', () => {
    expect(length('45°')).toBe(0);
    expect(angle('45mm')).toBe(0);
  });

  it('scales an area as KiCad does: once in an expression, twice for a unit it reads itself', () => {
    const area = (text: string) => parseValue(text, 'area', 'mm2');
    expect(area('5')).toBe(5);
    expect(area('5 mm²')).toBe(5);
    expect(area('5 mm2')).toBe(5);
    expect(area('1in')).toBe(25.4);
    expect(area('10 mils')).toBeCloseTo(0.0064516, 9);
  });

  it('takes a unitless number with KiCad’s SI prefixes', () => {
    const number = (text: string) => parseValue(text, 'number', 'mm');
    expect(number('4k7')).toBe(4700);
    expect(number('2*3')).toBe(6);
    expect(number('1.5M')).toBe(1500000);
  });

  it('a_refused_value_returns_null_and_the_field_keeps_the_text', () => {
    for (const text of ['r', '1+', '1 / 0', '1..2', '10 mmm', '1;', 'x = 1', '2*10mils', '5 parsecs']) {
      expect(length(text), text).toBeNull();
      expect(commitText(text, 'length'), text).toEqual({ text, value: null });
    }
    expect(angle('north')).toBeNull();
  });

  it('shows the result of an expression once it is committed, and keeps a unit it reads itself', () => {
    expect(commitText('2*0.635', 'length')).toEqual({ text: '1.27', value: 1.27 });
    expect(commitText('45°', 'angle')).toEqual({ text: '45', value: 45 });
    expect(commitText('10 mils', 'length')).toEqual({ text: '10 mils', value: 0.254 });
    expect(commitText('', 'length')).toEqual({ text: '', value: 0 });
  });

  it('shows values with their unit, as the panel does', () => {
    expect(formatValue(2.54, 'length')).toBe('2.54 mm');
    expect(formatValue(1 / 3, 'length')).toBe('0.333333 mm');
    expect(formatValue(53.13010235, 'angle')).toBe('53.1301°');
    expect(formatValue(1e-7, 'angle')).toBe('0.0000001°');
    expect(formatValue(5, 'area')).toBe('5 mm²');
    expect(formatValue(-0, 'number')).toBe('0');
    expect(formatNumber(10, 'length')).toBe('10');
  });
});
