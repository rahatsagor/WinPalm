import { enableAutoUnmount, flushPromises, mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import SettingsSheet from '../src/components/SettingsSheet.vue'
import { state } from '../src/lib/connection'
import { resetSettings, settings } from '../src/lib/settings'
import { buildPayload, settingsBackup } from '../src/lib/settingsSync'

enableAutoUnmount(afterEach)

const sheet = () => document.querySelector<HTMLElement>('[role="dialog"][aria-label="Settings"]')!
const panel = () => sheet().querySelector<HTMLElement>('[role="tabpanel"]')!
const button = (root: HTMLElement, text: string) =>
  Array.from(root.querySelectorAll('button')).find((element) => element.textContent?.trim() === text)!

async function select(label: string) {
  button(sheet(), label).click()
  await flushPromises()
}

beforeEach(() => {
  resetSettings()
  settings.tab = 'trackpad'
  state.status = 'connected'
  state.hostName = 'Studio PC'
  state.hostVersion = '0.3.2'
  state.latency = 7
  state.features = { voice: false, permission: true, secure: false, shell: false, display: true, displayOriginal: false }
  settingsBackup.error = ''
  mount(SettingsSheet, { attachTo: document.body })
})

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('phone settings', () => {
  it('adds, reorders, renames and removes Quick Actions without running them or changing the shared Deck', async () => {
    const deck = JSON.stringify(state.deck)
    sheet().querySelector<HTMLButtonElement>('[aria-label="Quick Actions"]')!.click()
    await flushPromises()
    await vi.dynamicImportSettled()
    const named = (name: string) => document.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`)!
    button(sheet(), 'Add quick action').click()
    await flushPromises()
    const dialog = document.querySelector<HTMLElement>('[role="dialog"][aria-label="New action"]')!
    button(dialog, 'Run automation').click()
    await flushPromises()
    expect(button(dialog, 'Save').disabled).toBe(true)
    button(dialog, 'Media & sound').click()
    await flushPromises()
    button(dialog, 'Volume Up').click()
    await flushPromises()
    const label = dialog.querySelector('input')!
    label.value = ' Louder '
    label.dispatchEvent(new Event('input', { bubbles: true }))
    button(dialog, 'Save').click()
    await flushPromises()
    expect(settings.quickActions.at(-1)).toEqual({ label: 'Louder', action: { kind: 'media', key: 'volumeUp' } })
    expect(panel().textContent).not.toContain('Add quick action')
    named('Move Louder up').click()
    await nextTick()
    expect(settings.quickActions.at(-2)?.label).toBe('Louder')
    named('Edit Louder').click()
    await nextTick()
    button(document.body, 'Mute').click()
    await nextTick()
    document.querySelector<HTMLButtonElement>('[aria-label="Edit action"] [aria-label="Close"]')!.click()
    await nextTick()
    expect(settings.quickActions.at(-2)?.action).toEqual({ kind: 'media', key: 'volumeUp' })
    named('Edit Copy').click()
    await nextTick()
    named('Remove quick action').click()
    await nextTick()
    sheet().querySelector<HTMLButtonElement>('[aria-label="Quick Actions"]')!.click()
    await nextTick()
    expect(settings.showQuickActions).toBe(false)
    expect(settings.quickActions.map((item) => item.action.kind === 'system' ? item.action.name : item.action.kind === 'media' ? item.action.key : '')).toEqual(['paste', 'undo', 'volumeUp', 'spotlight'])
    expect(JSON.stringify(state.deck)).toBe(deck)
  })

  it('does not overwrite a replacement shortcut if settings changed with an editor open', async () => {
    settings.showQuickActions = true
    document.body.innerHTML = ''
    mount(SettingsSheet, { attachTo: document.body })
    await flushPromises()
    await vi.dynamicImportSettled()
    document.querySelector<HTMLButtonElement>('button[aria-label="Edit Copy"]')!.click()
    await nextTick()
    settings.quickActions = [{ label: 'Next', action: { kind: 'media', key: 'next' } }]
    await nextTick()
    expect(button(document.body, 'Save').disabled).toBe(true)
    expect(document.querySelector('[aria-label="Remove quick action"]')).toBeNull()
    expect(settings.quickActions[0]?.label).toBe('Next')
  })

  it('shows connection facts and opens every feature tab without legacy advanced toggles', async () => {
    expect(sheet().querySelector('section.card')?.textContent).toContain('Studio PC')
    expect(sheet().querySelector('section.card')?.textContent).toContain('WinPalm 0.3.2 · Connected · 7 ms')
    expect(sheet().querySelector('section.card')?.textContent).toContain('Not encrypted')
    expect(sheet().querySelector('section.card')?.textContent).toContain('Others on this Wi-Fi')
    expect(sheet().querySelectorAll('[role="tab"]')).toHaveLength(5)
    expect(sheet().textContent).not.toContain('Show advanced settings')
    expect(buildPayload().settings).not.toHaveProperty('showAdvanced')
    expect(panel().querySelector('[aria-label="Acceleration"]')).not.toBeNull()
    expect(panel().querySelector('[aria-label="Hold to keep scrolling"]')).not.toBeNull()
    await select('Keyboard')
    expect(panel().textContent).toContain('Dictation setup')
    expect(panel().textContent).toContain('Enable local voice typing')
    expect(panel().querySelector('[aria-label="Sticky shortcut modifiers"]')).not.toBeNull()
    expect(panel().querySelector('[aria-label="Send text as"]')).not.toBeNull()
    await select('Display')
    await vi.dynamicImportSettled()
    await flushPromises()
    const hd = Array.from(panel().querySelectorAll('button')).find((element) => element.textContent?.includes('HD text'))
    expect(hd?.disabled).toBe(true)
    state.features.displayOriginal = true
    await flushPromises()
    hd?.click()
    expect(settings.displayQuality).toBe('original')
    await select('Deck')
    expect(panel().querySelector('[aria-label="Button size"]')).not.toBeNull()
    expect(settings.tab).toBe('trackpad')
  })

  it('shows encryption status and tailored voice typing setup guidance for each connection and feature state', async () => {
    const hostCard = () => sheet().querySelector<HTMLElement>('section.card')!
    expect(hostCard().textContent).toContain('Not encrypted')
    expect(hostCard().textContent).toContain('Others on this Wi-Fi')

    await select('Keyboard')
    const panelText = () => panel().textContent!
    expect(panelText()).toContain('trusted HTTPS connection')
    expect(panelText()).toContain('Enable local voice typing')

    state.features.voice = true
    await flushPromises()
    expect(panelText()).toContain('Phone setup → Encrypted HTTPS & Voice Typing')
    expect(panelText()).not.toContain('Enable local voice typing')

    state.features.secure = true
    state.features.voice = false
    await flushPromises()
    expect(hostCard().textContent).toContain('Encrypted')
    expect(hostCard().textContent).not.toContain('Not encrypted')
    expect(hostCard().textContent).not.toContain('Others on this Wi-Fi')
    expect(panelText()).toContain('Check setup')

    state.features.voice = true
    vi.stubGlobal('isSecureContext', true)
    vi.stubGlobal('navigator', { ...navigator, mediaDevices: { getUserMedia: vi.fn() } })
    vi.stubGlobal('AudioWorkletNode', class {})
    document.body.innerHTML = ''
    mount(SettingsSheet, { attachTo: document.body })
    await select('Keyboard')
    expect(panelText()).toContain('Voice typing is ready')
  })

  it('lets the keyboard select tabs and Escape close only the gesture editor', async () => {
    const first = button(sheet(), 'Trackpad')
    first.focus()
    first.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    await flushPromises()
    expect(document.activeElement).toBe(button(sheet(), 'Gestures'))
    expect(document.activeElement?.getAttribute('aria-selected')).toBe('true')
    const swipe = Array.from(panel().querySelectorAll('button')).find((element) => element.textContent?.includes('Swipe up'))!
    swipe.focus()
    swipe.click()
    await flushPromises()
    const editor = document.querySelector<HTMLElement>('[role="dialog"][aria-label="Three-finger swipe up"]')!
    for (const kind of ['Run automation', 'Mouse click', 'Sequence', 'Wait']) expect(button(editor, kind)).toBeDefined()
    expect(button(editor, 'PowerShell command')).toBeUndefined()
    state.features.shell = true
    await flushPromises()
    expect(button(editor, 'PowerShell command')).toBeDefined()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }))
    await flushPromises()
    expect(editor.isConnected).toBe(false)
    expect(document.activeElement).toBe(swipe)
    expect(sheet().isConnected).toBe(true)
  })

  it('omits latency until measured on the current connection', async () => {
    state.latency = null
    await nextTick()
    expect(sheet().querySelector('section.card')?.textContent).toContain('WinPalm 0.3.2 · Connected')
    expect(sheet().querySelector('section.card')?.textContent).not.toContain('Connected ·')
  })

  it('keeps device backup retry below the feature panel during a reconnect', async () => {
    settingsBackup.error = 'Could not save.'
    state.status = 'reconnecting'
    await flushPromises()
    const retry = button(sheet(), 'Retry saving to the PC')
    expect(retry.disabled).toBe(true)
    expect(panel().contains(retry)).toBe(false)
    expect(panel().compareDocumentPosition(retry) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(sheet().querySelector('section.card')?.textContent).toContain('Reconnecting…')
  })
})
