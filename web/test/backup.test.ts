import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'

let backup: typeof import('../src/lib/backup')
let prefs: typeof import('../src/lib/settings')
let boards: typeof import('../src/lib/customKeyboards')

beforeEach(async () => {
  vi.useFakeTimers()
  localStorage.clear()
  vi.resetModules()
  prefs = await import('../src/lib/settings')
  boards = await import('../src/lib/customKeyboards')
  const sync = await import('../src/lib/settingsSync')
  sync.installSettingsSync()
  backup = await import('../src/lib/backup')
})

afterEach(() => { vi.useRealTimers() })

describe('device backups', () => {
  it('round trips preferences and custom keyboards while preserving identity and pairing', async () => {
    prefs.settings.theme = 'dark'
    prefs.settings.pointerSpeed = 2
    prefs.settings.quickActions = [{ label: 'Next', action: { kind: 'media', key: 'next' } }]
    boards.keyboards.boards[0]!.name = 'My presentation'
    localStorage.setItem('winpalm.token', 'private-token')
    localStorage.setItem('winpalm.deviceId', 'private-id')
    prefs.settings.deviceName = 'Old phone'
    const json = backup.exportBackup(123)
    expect(json).not.toContain('private-token')
    expect(json).not.toContain('private-id')
    expect(json).not.toContain('Old phone')
    prefs.settings.theme = 'light'
    prefs.settings.quickActions = prefs.defaultSettings().quickActions
    prefs.settings.deviceName = 'New phone'
    prefs.settings.rememberDevice = false
    prefs.settings.deckPage = 'current-page'
    boards.keyboards.boards[0]!.name = 'Changed'
    expect(backup.restoreBackup(backup.readBackup(json))).toBe(true)
    expect(prefs.settings.theme).toBe('dark')
    expect(prefs.settings.pointerSpeed).toBe(2)
    expect(prefs.settings.quickActions).toEqual([{ label: 'Next', action: { kind: 'media', key: 'next' } }])
    expect(boards.keyboards.boards[0]!.name).toBe('My presentation')
    expect(prefs.settings.deviceName).toBe('New phone')
    expect(prefs.settings.rememberDevice).toBe(false)
    expect(prefs.settings.deckPage).toBe('current-page')
    expect(localStorage.getItem('winpalm.token')).toBe('private-token')
    await nextTick()
    vi.advanceTimersByTime(2000)
    expect(JSON.parse(localStorage.getItem('winpalm.settings')!).theme).toBe('dark')
    expect(JSON.parse(localStorage.getItem('winpalm.keyboards')!).boards[0].name).toBe('My presentation')
  })

  it('restores sequence gestures regardless of JSON property order', () => {
    prefs.settings.threeFinger.tap = { kind: 'sequence', steps: [{ kind: 'text', text: 'Hello' }, { kind: 'delay', ms: 100 }] }
    const raw = JSON.parse(backup.exportBackup())
    raw.setup.settings.threeFinger = Object.fromEntries(Object.entries(raw.setup.settings.threeFinger).reverse())
    expect(backup.restoreBackup(backup.readBackup(JSON.stringify(raw)))).toBe(true)
    expect(prefs.settings.threeFinger.tap?.kind).toBe('sequence')
  })

  it.each(['json', 'format', 'version', 'size', 'keyboard', 'gesture', 'quick action', 'setting'] as const)('rejects a damaged %s without changing the current setup', (kind) => {
    const before = backup.exportBackup(123)
    const raw = JSON.parse(before)
    let json = before
    if (kind === 'json') json = '{'
    else if (kind === 'format') raw.format = 'deck'
    else if (kind === 'version') raw.version = 99
    else if (kind === 'size') json = ' '.repeat(backup.MAX_BACKUP_BYTES + 1)
    else if (kind === 'keyboard') raw.setup.keyboards[0].keys[0].w = 99
    else if (kind === 'gesture') raw.setup.settings.threeFinger.tap = { kind: 'system', name: 'madeUp' }
    else if (kind === 'quick action') raw.setup.settings.quickActions[0].action = { kind: 'system', name: 'constructor' }
    else raw.setup.settings.pointerSpeed = 'fast'
    if (json === before) json = JSON.stringify(raw)
    expect(() => backup.readBackup(json)).toThrow()
    expect(backup.exportBackup(123)).toBe(before)
  })

  it('keeps newer preferences and ignores removed legacy ones when restoring an older backup', () => {
    const raw = JSON.parse(backup.exportBackup())
    delete raw.setup.settings.sidewaysTurn
    raw.setup.settings.showAdvanced = true
    prefs.settings.sidewaysTurn = 'right'
    expect(backup.restoreBackup(backup.readBackup(JSON.stringify(raw)))).toBe(true)
    expect(prefs.settings.sidewaysTurn).toBe('right')
    expect(prefs.settings).not.toHaveProperty('showAdvanced')
  })

  it('migrates legacy keyboard and scrollRail settings instead of rejecting them', () => {
    prefs.settings.keyboard = 'auto'
    prefs.settings.scrollStrip = 'long'
    prefs.settings.scrollStripSide = 'right'
    const base = JSON.parse(backup.exportBackup())
    base.setup.settings.keyboard = 'mac'
    delete base.setup.settings.scrollStrip
    delete base.setup.settings.scrollStripSide
    base.setup.settings.scrollRail = 'left'

    expect(backup.restoreBackup(backup.readBackup(JSON.stringify(base)))).toBe(true)
    expect(prefs.settings.keyboard).toBe('pc')
    expect(prefs.settings.scrollStrip).toBe('short')
    expect(prefs.settings.scrollStripSide).toBe('left')

    base.setup.settings.scrollRail = 'off'
    expect(backup.restoreBackup(backup.readBackup(JSON.stringify(base)))).toBe(true)
    expect(prefs.settings.scrollStrip).toBe('off')
    expect(prefs.settings.scrollStripSide).toBe('right')

    base.setup.settings.scrollRail = 'right'
    expect(backup.restoreBackup(backup.readBackup(JSON.stringify(base)))).toBe(true)
    expect(prefs.settings.scrollStrip).toBe('short')
    expect(prefs.settings.scrollStripSide).toBe('right')

    base.setup.settings.scrollStrip = 'long'
    base.setup.settings.scrollStripSide = 'left'
    base.setup.settings.scrollRail = 'off'
    expect(backup.restoreBackup(backup.readBackup(JSON.stringify(base)))).toBe(true)
    expect(prefs.settings.scrollStrip).toBe('long')
    expect(prefs.settings.scrollStripSide).toBe('left')
  })

  it.each([
    { keyboard: 'dvorak' },
    { scrollRail: 'diagonal' },
    { scrollRail: 'left', scrollStrip: 'huge' },
  ])('still rejects malformed setting %j without changing the current setup', (badFields) => {
    const before = backup.exportBackup(123)
    const raw = JSON.parse(before)
    Object.assign(raw.setup.settings, badFields)
    expect(() => backup.readBackup(JSON.stringify(raw))).toThrow()
    expect(backup.exportBackup(123)).toBe(before)
  })
})

describe('strict keyboard backup validation', () => {
  it.each(['duplicate-key', 'missing-name', 'trackpad-type', 'long-id', 'foreign-format'] as const)('rejects %s atomically instead of silently repairing it', (problem) => {
    const before = backup.exportBackup(123)
    const raw = JSON.parse(before)
    const board = raw.setup.keyboards[0]
    if (problem === 'duplicate-key') board.keys[1].id = board.keys[0].id
    else if (problem === 'missing-name') delete board.name
    else if (problem === 'trackpad-type') board.trackpad = 'yes'
    else if (problem === 'long-id') board.keys[0].id = 'x'.repeat(80)
    else raw.format = 'cmdpalm-device'
    expect(() => backup.readBackup(JSON.stringify(raw))).toThrow()
    expect(backup.exportBackup(123)).toBe(before)
  })
})
