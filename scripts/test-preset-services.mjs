import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const rootDir = fileURLToPath(new URL('../', import.meta.url))
const sharedPath = path.join(rootDir, 'shared', 'preset-services.json')
const tsPath = path.join(rootDir, 'src', 'constants', 'presetServices.ts')
const rsPath = path.join(
  rootDir,
  'src-tauri',
  'src',
  'core',
  'preset_services.rs',
)

const VALID_CATEGORIES = new Set([
  'ai',
  'social',
  'dev',
  'media',
  'game',
  'general',
])
const VALID_MATCH_TYPES = new Set([
  'domain-suffix',
  'domain',
  'domain-regex',
  'domain-keyword',
  'ip-cidr',
])

test('shared preset-services.json satisfies schema and uniqueness invariants', () => {
  const raw = fs.readFileSync(sharedPath, 'utf8')
  const presets = JSON.parse(raw)
  assert.ok(Array.isArray(presets))
  assert.equal(presets.length, 35)

  const seenIds = new Set()
  const seenNames = new Set()
  for (const preset of presets) {
    assert.equal(typeof preset.id, 'string')
    assert.ok(preset.id.length > 0)
    assert.ok(!seenIds.has(preset.id), `duplicate preset id: ${preset.id}`)
    seenIds.add(preset.id)

    assert.equal(typeof preset.name, 'string')
    assert.ok(preset.name.length > 0)
    assert.ok(
      !seenNames.has(preset.name),
      `duplicate preset name: ${preset.name}`,
    )
    seenNames.add(preset.name)

    assert.ok(
      VALID_CATEGORIES.has(preset.category),
      `invalid category: ${preset.category}`,
    )
    assert.ok(
      VALID_MATCH_TYPES.has(preset.matchType),
      `invalid matchType: ${preset.matchType}`,
    )
    assert.ok(Array.isArray(preset.domains) && preset.domains.length > 0)
    for (const domain of preset.domains) {
      assert.equal(typeof domain, 'string')
      assert.ok(domain.trim().length > 0)
    }
    assert.equal(typeof preset.description, 'string')
    assert.equal(typeof preset.iconKey, 'string')
    assert.equal(typeof preset.color, 'string')
  }
})

test('frontend TS and Rust backend both consume shared/preset-services.json', () => {
  const tsSource = fs.readFileSync(tsPath, 'utf8')
  assert.ok(tsSource.includes('shared/preset-services.json'))
  assert.ok(!tsSource.includes("id: 'openai'"))

  const rsSource = fs.readFileSync(rsPath, 'utf8')
  assert.ok(rsSource.includes('shared/preset-services.json'))
})
