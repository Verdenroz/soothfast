import assert from "node:assert/strict";
import test from "node:test";
import { DEFAULTS, parseBotConfig } from "../src/config.ts";

const parsed = (toml: string) => {
  const result = parseBotConfig(toml);
  assert.ok(result.ok, result.ok ? "" : result.reason);
  return result.config;
};

const rejected = (toml: string) => {
  const result = parseBotConfig(toml);
  assert.ok(!result.ok);
  return result.reason;
};

test("a document without [bot] yields the defaults with labels off", () => {
  assert.deepEqual(parsed('[site]\nname = "x"\n'), DEFAULTS);
  assert.equal(parsed("").labels, false);
});

test("labels = true opts in and keeps the other defaults", () => {
  assert.deepEqual(parsed("[bot]\nlabels = true\n"), {
    ...DEFAULTS,
    labels: true,
  });
});

test("accept is off by default and needs no labels", () => {
  assert.equal(parsed("[bot]\nlabels = true\n").accept, false);
  assert.deepEqual(parsed("[bot]\naccept = true\n"), {
    ...DEFAULTS,
    accept: true,
  });
});

test("every key can be overridden", () => {
  const config = parsed(`[bot]
labels = true
accept = true
merge_labels = ["ship", 'land']
update_labels = []
update_all = true
update = "always"
ignore_labels = ["hold"] # trailing comment
merge_method = "rebase"
`);
  assert.deepEqual(config, {
    labels: true,
    accept: true,
    mergeLabels: ["ship", "land"],
    updateLabels: [],
    updateAll: true,
    update: "always",
    ignoreLabels: ["hold"],
    mergeMethod: "rebase",
  });
});

test("update defaults to needed and accepts needed or always", () => {
  assert.equal(parsed("[bot]\nlabels = true\n").update, "needed");
  assert.equal(parsed('[bot]\nupdate = "needed"\n').update, "needed");
  assert.equal(parsed('[bot]\nupdate = "always"\n').update, "always");
});

test("arrays can span lines and carry escapes", () => {
  const config = parsed(`[bot]
merge_labels = [
  "a\\"b",  # note
  "c,d",
]
`);
  assert.deepEqual(config.mergeLabels, ['a"b', "c,d"]);
});

test("other tables are skipped, including a fake [bot] in a string", () => {
  const config = parsed(`[site]
about = """
[bot]
labels = true
"""
raw = '''
[bot]
merge_method = "bogus"
'''
nav = [
  "[bot]",
  ["x"],
]

[bot]
labels = true

[[other]]
labels = "not a bool"
`);
  assert.deepEqual(config, { ...DEFAULTS, labels: true });
});

test("a [bot] header inside a comment is ignored", () => {
  assert.equal(parsed("# [bot]\n[site]\nlabels = 1\n").labels, false);
});

test("subtables and array tables named bot are not the bot table", () => {
  assert.equal(parsed("[bot.extra]\nlabels = true\n").labels, false);
  assert.equal(parsed("[[bot]]\nlabels = true\n").labels, false);
});

test("the gate's perf_accepted_labels and [[bot.label]] entries leave the config unchanged", () => {
  const config = parsed(`[bot]
labels = true
perf_accepted_labels = ["waive"]

[[bot.label]]
name = "waive"
color = "fbca04"
unknown = 1
`);
  assert.deepEqual(config, { ...DEFAULTS, labels: true });
});

test("the plan's landing_paths and slug leave the config unchanged", () => {
  const config = parsed(`[bot]
labels = true
landing_paths = ["docs/generated/**", "TREND.md"]
slug = "acme-bot"
`);
  assert.deepEqual(config, { ...DEFAULTS, labels: true });
});

const malformed = [
  ["unknown key", "[bot]\nmerge_label = []\n", /unknown keys: merge_label/],
  ["non-boolean labels", '[bot]\nlabels = "yes"\n', /labels must be/],
  [
    "scalar perf_accepted_labels",
    '[bot]\nperf_accepted_labels = "a"\n',
    /perf_accepted_labels must be/,
  ],
  ["scalar landing_paths", '[bot]\nlanding_paths = "docs/**"\n', /landing_paths must be/],
  ["slug not a string", "[bot]\nslug = true\n", /slug must be a string/],
  ["scalar label list", '[bot]\nmerge_labels = "a"\n', /array of strings/],
  ["non-string item", "[bot]\nmerge_labels = [1]\n", /unreadable/],
  ["unterminated array", '[bot]\nmerge_labels = ["a"\n', /unreadable/],
  [
    "bad merge method",
    '[bot]\nmerge_method = "ff"\n',
    /squash, merge or rebase/,
  ],
  ["update_all not a flag", '[bot]\nupdate_all = "yes"\n', /update_all must be true or false/],
  ["bad update mode", '[bot]\nupdate = "never"\n', /update must be needed or always/],
  ["repeated key", "[bot]\nlabels = true\nlabels = false\n", /repeats labels/],
  ["repeated table", "[bot]\n[site]\n[bot]\n", /defined twice/],
  ["line without =", "[bot]\nlabels\n", /invalid line/],
] as const;

for (const [name, toml, reason] of malformed) {
  test(`malformed [bot] is rejected: ${name}`, () => {
    assert.match(rejected(toml), reason);
  });
}

test("a root-level dotted key for bot is rejected", () => {
  assert.match(rejected("bot.labels = true\n"), /table header/);
});

test("a root-level inline table for bot is rejected", () => {
  assert.match(rejected("bot = { labels = true }\n"), /table header/);
});
