// Material 3 colours from one seed colour, as CSS variables.
import {
  argbFromHex,
  Hct,
  hexFromArgb,
  MaterialDynamicColors,
  SchemeFidelity,
} from '@material/material-color-utilities'

export const DEFAULT_SEED = '#228b22'

const ROLES = [
  'primary', 'onPrimary', 'primaryContainer', 'onPrimaryContainer',
  'secondary', 'onSecondary', 'secondaryContainer', 'onSecondaryContainer',
  'tertiary', 'onTertiary', 'tertiaryContainer', 'onTertiaryContainer',
  'error', 'onError', 'errorContainer', 'onErrorContainer',
  'surface', 'surfaceDim', 'surfaceBright', 'surfaceContainerLowest', 'surfaceContainerLow',
  'surfaceContainer', 'surfaceContainerHigh', 'surfaceContainerHighest',
  'onSurface', 'onSurfaceVariant', 'outline', 'outlineVariant', 'inverseSurface', 'inverseOnSurface',
] as const

const kebab = (s: string) => s.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase())

export function schemeCss(seed: string): string {
  const block = (dark: boolean) => {
    const s = new SchemeFidelity(Hct.fromInt(argbFromHex(seed)), dark, 0)
    return ROLES.map((r) => `--md-${kebab(r)}:${hexFromArgb(MaterialDynamicColors[r].getArgb(s))}`).join(';')
  }
  return `:root{${block(false)}}\n.dark{${block(true)}}\n`
}
