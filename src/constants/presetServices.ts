import rawPresetServices from '../../shared/preset-services.json'
import type { TranslationKey } from '../i18n'
import type { PortRuleMatchType } from '../types'

export type ServiceCategory =
  | 'all'
  | 'ai'
  | 'social'
  | 'dev'
  | 'media'
  | 'game'
  | 'general'

export interface PresetService {
  /** Stable id used to resolve localized display text. */
  id: string
  /** Canonical name persisted in saved rules; display text is localized by id. */
  name: string
  category: Exclude<ServiceCategory, 'all'>
  /** Canonical fallback description; display text is localized by id. */
  description: string
  domains: string[]
  matchType: PortRuleMatchType
  iconKey: string
  color: string
}

export const SERVICE_CATEGORIES: {
  id: ServiceCategory
  labelKey: TranslationKey
}[] = [
  { id: 'all', labelKey: 'rules.presetCategory.all' },
  { id: 'ai', labelKey: 'rules.presetCategory.ai' },
  { id: 'social', labelKey: 'rules.presetCategory.social' },
  { id: 'dev', labelKey: 'rules.presetCategory.dev' },
  { id: 'media', labelKey: 'rules.presetCategory.media' },
  { id: 'game', labelKey: 'rules.presetCategory.game' },
  { id: 'general', labelKey: 'rules.presetCategory.general' },
]

/**
 * Display text for a preset service is keyed by its stable id, so switching the
 * UI language never changes the canonical name persisted in saved rules.
 */
export function presetServiceI18nKey(
  id: string,
  field: 'name' | 'description',
): TranslationKey {
  return `rules.presetService.${id}.${field}` as TranslationKey
}

export const PRESET_SERVICES: PresetService[] =
  rawPresetServices as PresetService[]
