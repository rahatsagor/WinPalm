import { enableAutoUnmount, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let conn: typeof import('../src/lib/connection')

enableAutoUnmount(afterEach)

beforeEach(async () => {
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('fetch', () => Promise.reject(new Error('offline')))
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('winpalm.token', 'saved')
  vi.resetModules()
  conn = await import('../src/lib/connection')
})

afterEach(() => {
  conn.disconnect(false)
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

function connect() {
  conn.connect()
  const socket = lastSocket()
  socket.open()
  socket.receive(welcome)
  return socket
}

/** A screen reader's click: no press before it, so a detail of 0. */
const readerClick = (el: Element) => el.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, detail: 0 }))
const enter = (el: Element) => el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', bubbles: true, cancelable: true }))

describe('controls used without touch', () => {
  it('confirms Release all without putting a tappable banner over the next control', async () => {
    const socket = connect()
    const { default: SideRail } = await import('../src/components/SideRail.vue')
    const { default: Toasts } = await import('../src/components/Toasts.vue')
    const rail = mount(SideRail)
    const notices = mount(Toasts)
    await rail.get('[aria-label="Release all keys and buttons"]').trigger('click')
    expect(socket.sent.at(-1)).toEqual({ t: 'release' })
    expect(notices.get('[role="status"]').text()).toContain('Released all keys and buttons')
    expect(notices.find('button').exists()).toBe(false)
    await rail.get('[aria-label="Settings"]').trigger('click')
    expect(rail.emitted('settings')).toHaveLength(1)
  })

  it('runs a Quick Action once without a tab switch, and prevents input behind the viewer or during a pause or reconnect', async () => {
    const socket = connect()
    const { default: TrackpadView } = await import('../src/views/TrackpadView.vue')
    const { settings } = await import('../src/lib/settings')
    const { viewerFullscreen } = await import('../src/lib/display')
    const action = { kind: 'keys' as const, code: 0x11, mods: 1, char: 't' }
    settings.quickActions = [{ label: 'New tab', action }, { label: '', action: { kind: 'system', name: 'copy' } }]
    const view = mount(TrackpadView, { attachTo: document.body })
    const row = '[aria-label="Quick Actions"]'
    const pad = view.get('.trackpad').element
    expect(view.find(row).exists()).toBe(false)
    settings.showQuickActions = true
    await view.vm.$nextTick()
    expect(view.get(row).findAll('button').map(b => b.text())).toEqual(['New tab', 'Copy'])
    readerClick(view.get(`${row} button`).element)
    expect(settings.tab).toBe('trackpad')
    expect(view.get('.trackpad').element).toBe(pad)
    await view.get('[aria-label="Type on the PC"]').trigger('click')
    expect(view.find(row).exists()).toBe(false)
    await view.findAll('button').find(b => b.text() === 'Hide typing')!.trigger('click')
    const button = view.get(`${row} button`)
    viewerFullscreen.value = true
    readerClick(button.element)
    viewerFullscreen.value = false
    socket.receive({ t: 'features', features: { ...welcome.features, permission: false } })
    readerClick(button.element)
    socket.receive({ t: 'features', features: welcome.features })
    socket.receive({ t: 'paused', paused: true })
    readerClick(button.element)
    socket.receive({ t: 'paused', paused: false })
    socket.drop()
    await view.vm.$nextTick()
    expect(button.attributes('disabled')).toBeDefined()
    readerClick(button.element)
    expect(socket.sent.filter(m => m.t === 'action')).toEqual([{ t: 'action', action, id: expect.any(Number) }])
  })

  it('keeps repeatable controls responsive while a PC automation is pending and allows retry after failure', async () => {
    const socket = connect()
    const { default: QuickActions } = await import('../src/components/QuickActions.vue')
    const { settings } = await import('../src/lib/settings')
    settings.showQuickActions = true
    settings.quickActions = [
      { label: '', action: { kind: 'shortcut', name: 'Focus' } },
      { label: '', action: { kind: 'media', key: 'volumeDown' } },
    ]
    const view = mount(QuickActions, { attachTo: document.body })
    const shortcut = view.get('button:first-child')
    const volume = view.get('button:last-child')
    expect(shortcut.text()).toBe('Focus')
    readerClick(shortcut.element)
    readerClick(shortcut.element)
    readerClick(volume.element)
    readerClick(volume.element)
    await view.vm.$nextTick()
    const sent = socket.sent.filter(m => m.t === 'action')
    expect(sent.map(m => m.action)).toEqual([
      { kind: 'shortcut', name: 'Focus' }, { kind: 'media', key: 'volumeDown' }, { kind: 'media', key: 'volumeDown' },
    ])
    expect(shortcut.attributes('aria-busy')).toBe('true')
    expect(shortcut.attributes('disabled')).toBeDefined()
    socket.receive({ t: 'actionResult', id: sent[0]!.id, ok: false, message: 'Automation not found.' })
    await Promise.resolve()
    await view.vm.$nextTick()
    expect(conn.state.notices).toMatchObject([{ message: 'Automation not found.', level: 'error' }])
    expect(shortcut.attributes('disabled')).toBeUndefined()
    readerClick(shortcut.element)
    expect(socket.sent.at(-1)).toMatchObject({ t: 'action', action: { kind: 'shortcut', name: 'Focus' } })
  })

  it('finds the pointer without a display stream or click buttons, only on a connected, unpaused PC that supports it', async () => {
    const socket = connect()
    const { default: TrackpadView } = await import('../src/views/TrackpadView.vue')
    const { settings } = await import('../src/lib/settings')
    settings.clickButtons = false
    const view = mount(TrackpadView)
    const locator = '[aria-label="Find My Pointer"]'
    expect(view.find(locator).exists()).toBe(false)
    socket.receive({ t: 'features', features: { ...welcome.features, findPointer: true } })
    await view.vm.$nextTick()
    const button = view.get(locator)
    readerClick(button.element)
    socket.receive({ t: 'paused', paused: true })
    await view.vm.$nextTick()
    expect(button.attributes('disabled')).toBeDefined()
    readerClick(button.element)
    socket.drop()
    await view.vm.$nextTick()
    expect(button.attributes('disabled')).toBeDefined()
    expect(socket.sent.filter(m => m.t !== 'hello')).toEqual([{ t: 'action', action: { kind: 'system', name: 'findPointer' } }])
  })

  it('releases only the click bar owner when pointer capture is lost', async () => {
    const socket = connect()
    const input = await import('../src/lib/input')
    const { default: ClickBar } = await import('../src/components/ClickBar.vue')
    const view = mount(ClickBar, { attachTo: document.body })
    const left = view.find('[aria-label="left mouse button"]').element
    const other = input.buttonDown('left')
    const pointer = (type: string) => left.dispatchEvent(new PointerEvent(type, { pointerId: 1, pointerType: 'touch', bubbles: true }))
    pointer('pointerdown')
    pointer('lostpointercapture')
    expect(socket.sent.filter(message => message.t === 'button')).toMatchObject([{ op: 'down' }])
    other()
    expect(socket.sent.filter(message => message.t === 'button')).toMatchObject([{ op: 'down' }, { op: 'up' }])
    pointer('lostpointercapture'); pointer('pointerup')
    expect(socket.sent.filter(message => message.t === 'button')).toHaveLength(2)
  })
  it('ignores old button and media cleanup after release, pause and reconnect', async () => {
    const socket = connect()
    const input = await import('../src/lib/input')
    for (const reset of [() => input.releaseAll(), () => { socket.receive({ t: 'paused', paused: true }); socket.receive({ t: 'paused', paused: false }) }]) {
      const oldButton = input.buttonDown('left')
      const oldMedia = input.pressMedia('rewind')
      reset()
      const newButton = input.buttonDown('left')
      const newMedia = input.pressMedia('rewind')
      const before = socket.sent.length
      oldButton(); oldButton(); oldMedia(); oldMedia()
      expect(socket.sent).toHaveLength(before)
      newButton(); newMedia()
      expect(socket.sent.slice(-2)).toMatchObject([{ t: 'button', op: 'up' }, { t: 'media', op: 'up' }])
    }
    const old = input.pressMedia('rewind')
    socket.drop()
    conn.retryNow(); lastSocket().open(); lastSocket().receive(welcome)
    const current = input.pressMedia('rewind')
    const before = lastSocket().sent.length
    old()
    expect(lastSocket().sent).toHaveLength(before)
    current()
    expect(lastSocket().sent.at(-1)).toMatchObject({ t: 'media', op: 'up' })
  })
  it('keeps shared mouse and seeking keys held until the last finger lifts', async () => {
    const socket = connect()
    const input = await import('../src/lib/input')
    input.buttonDown('left')
    input.buttonDown('left')
    input.buttonUp('left')
    expect(socket.sent.filter((m) => m.t === 'button')).toMatchObject([{ button: 'left', op: 'down' }])
    input.buttonUp('left')
    expect(socket.sent.filter((m) => m.t === 'button')).toMatchObject([{ op: 'down' }, { op: 'up' }])

    const first = input.pressMedia('rewind')
    const second = input.pressMedia('rewind')
    first()
    first()
    expect(socket.sent.filter((m) => m.t === 'media')).toMatchObject([{ key: 'rewind', op: 'down' }])
    second()
    expect(socket.sent.filter((m) => m.t === 'media')).toMatchObject([{ op: 'down' }, { op: 'up' }])

    input.buttonDown('left')
    input.pressMedia('rewind')
    input.releaseAll()
    const before = socket.sent.length
    input.buttonUp('left')
    input.media('rewind', 'up')
    expect(socket.sent).toHaveLength(before)
    input.buttonDown('left')
    expect(socket.sent.at(-1)).toMatchObject({ t: 'button', op: 'down' })
  })

  it('reorders local tabs with Alt + Left without sending a lone Alt to Windows', async () => {
    const socket = connect()
    const { installHardwareKeyboard } = await import('../src/lib/hardware')
    const { default: GroupTabs } = await import('../src/components/GroupTabs.vue')
    installHardwareKeyboard()
    const view = mount(GroupTabs, { props: { items: [{ id: 'a', name: 'One' }, { id: 'b', name: 'Two' }], active: 'a', editing: true, label: 'Groups' }, attachTo: document.body })
    const tab = view.find('[data-group-id="b"]').element
    tab.dispatchEvent(new KeyboardEvent('keydown', { key: 'Alt', code: 'AltLeft', altKey: true, bubbles: true, cancelable: true }))
    tab.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', code: 'ArrowLeft', altKey: true, bubbles: true, cancelable: true }))
    tab.dispatchEvent(new KeyboardEvent('keyup', { key: 'ArrowLeft', code: 'ArrowLeft', altKey: true, bubbles: true, cancelable: true }))
    tab.dispatchEvent(new KeyboardEvent('keyup', { key: 'Alt', code: 'AltLeft', bubbles: true, cancelable: true }))
    expect(view.emitted('reorder')).toEqual([[['b', 'a']]])
    expect(socket.sent.filter((message) => message.t === 'key')).toEqual([])
  })
  it('click the PC from the click bar', async () => {
    const socket = connect()
    const { default: ClickBar } = await import('../src/components/ClickBar.vue')
    const view = mount(ClickBar, { attachTo: document.body })
    const left = view.find('[aria-label="left mouse button"]')
    expect(left.attributes('tabindex')).toBe('0')
    readerClick(left.element)
    enter(left.element)
    expect(socket.sent.filter((m) => m.t === 'button')).toMatchObject([
      { button: 'left', op: 'click' },
      { button: 'left', op: 'click' },
    ])
  })

  it('releases only the interrupted mouse button and ignores a late lift after reconnect', async () => {
    const socket = connect()
    const { default: ClickBar } = await import('../src/components/ClickBar.vue')
    const view = mount(ClickBar, { attachTo: document.body })
    const left = view.get('[aria-label="left mouse button"]')
    const right = view.get('[aria-label="right mouse button"]')
    await left.trigger('pointerdown', { pointerId: 1 })
    await right.trigger('pointerdown', { pointerId: 2 })
    await left.trigger('lostpointercapture', { pointerId: 1 })
    await left.trigger('pointerup', { pointerId: 1 })
    expect(socket.sent.filter(m => m.t === 'button')).toEqual([
      { t: 'button', button: 'left', op: 'down', mods: 0 },
      { t: 'button', button: 'right', op: 'down', mods: 0 },
      { t: 'button', button: 'left', op: 'up' },
    ])
    socket.drop()
    await Promise.resolve()
    const next = connect()
    await right.trigger('pointerdown', { pointerId: 3 })
    await right.trigger('lostpointercapture', { pointerId: 2 })
    expect(next.sent.filter(m => m.t === 'button')).toMatchObject([{ button: 'right', op: 'down' }])
    await right.trigger('lostpointercapture', { pointerId: 3 })
    expect(next.sent.filter(m => m.t === 'button')).toMatchObject([{ op: 'down' }, { op: 'up' }])
  })

  it('does not latch an interrupted modifier or leave a toolbar key held', async () => {
    const socket = connect()
    const { default: Composer } = await import('../src/components/Composer.vue')
    const { modifiers } = await import('../src/lib/input')
    const { settings } = await import('../src/lib/settings')
    const { Key } = await import('../src/lib/keys')
    settings.stickyModifiers = true
    const view = mount(Composer, { attachTo: document.body })
    const ctrl = view.get('[aria-label="Ctrl"]')
    await ctrl.trigger('pointerdown', { pointerId: 1 })
    await ctrl.trigger('lostpointercapture', { pointerId: 1 })
    expect(modifiers.active).toBe(0)
    const arrow = view.get('[aria-label="Right"]')
    await arrow.trigger('pointerdown', { pointerId: 2 })
    await arrow.trigger('lostpointercapture', { pointerId: 2 })
    expect(socket.sent.filter(m => m.t === 'key')).toMatchObject([
      { code: Key.Right, down: true, mods: 0 }, { code: Key.Right, down: false },
    ])
  })

  it('latch a modifier key like a tap', async () => {
    connect()
    const { default: ModKey } = await import('../src/components/ModKey.vue')
    const { modifiers } = await import('../src/lib/input')
    const { Key } = await import('../src/lib/keys')
    const { Mod } = await import('../src/lib/protocol')
    const { settings } = await import('../src/lib/settings')
    settings.stickyModifiers = true
    await import('vue').then(({ nextTick }) => nextTick())
    const view = mount(ModKey, { props: { mod: Mod.Command, code: Key.Command, symbol: '⌘', label: 'Command' }, attachTo: document.body })
    view.find('[role="button"]').element.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true }))
    expect(modifiers.status(Mod.Command)).toBe('latched')
  })

  it('tap the composer’s keys, without a hardware keyboard also sending Return', async () => {
    const socket = connect()
    const { installHardwareKeyboard } = await import('../src/lib/hardware')
    installHardwareKeyboard()
    const { Key } = await import('../src/lib/keys')
    const { default: Composer } = await import('../src/components/Composer.vue')
    const view = mount(Composer, { attachTo: document.body })
    const esc = view.find('[aria-label="Escape"]').element as HTMLElement
    const tabKey = view.find('[aria-label="Tab"]').element as HTMLElement
    esc.focus()
    const tabNav = new KeyboardEvent('keydown', { key: 'Tab', code: 'Tab', bubbles: true, cancelable: true })
    esc.dispatchEvent(tabNav)
    expect(tabNav.defaultPrevented).toBe(false)
    tabKey.focus()
    enter(tabKey)
    enter(view.find('[aria-label="Left"]').element)
    readerClick(view.find('[aria-label="Enter"]').element)
    expect(socket.sent.filter((m) => m.t === 'tap')).toMatchObject([{ code: Key.Tab }, { code: Key.Left }, { code: Key.Return }])
    expect(socket.sent.filter((m) => m.t === 'key')).toEqual([])
  })

  it.each(['leave', 'pause', 'disconnect', 'click'])('drops a pending clipboard read after %s', async (reason) => {
    const socket = connect()
    let finish!: (text: string) => void
    const readText = () => new Promise<string>(resolve => { finish = resolve })
    vi.stubGlobal('navigator', { ...navigator, clipboard: { readText } })
    const { default: Composer } = await import('../src/components/Composer.vue')
    const view = mount(Composer)
    await view.get('[aria-label="Paste the phone clipboard on the PC"]').trigger('click')
    if (reason === 'leave') view.unmount()
    else if (reason === 'pause') socket.receive({ t: 'paused', paused: true })
    else if (reason === 'click') conn.send({ t: 'button', op: 'click', button: 'left' })
    else socket.drop()
    await Promise.resolve()
    if (reason === 'pause') socket.receive({ t: 'paused', paused: false })
    if (reason === 'disconnect') connect()
    finish('late paste')
    await Promise.resolve()
    expect(FakeSocket.all.flatMap(s => s.sent).filter(m => m.t === 'text')).toEqual([])
  })
})

describe('forgetting a PC', () => {
  it('offers token reconnection after a retryable refusal from the PC', async () => {
    conn.connect()
    lastSocket().open()
    lastSocket().receive({ t: 'denied', reason: 'busy', retryAfter: 5 })
    const { default: ConnectView } = await import('../src/views/ConnectView.vue')
    const view = mount(ConnectView, { attachTo: document.body })
    expect(view.text()).toContain('quit and reopen WinPalm')
    await view.findAll('button').find((button) => button.text() === 'Reconnect')!.trigger('click')
    lastSocket().open()
    expect(lastSocket().sent[0]).toMatchObject({ t: 'hello', auth: { method: 'token', token: 'saved' } })
  })

  it('drops its app list', () => {
    const socket = connect()
    socket.receive({ t: 'apps', apps: [{ id: 'a', name: 'A', running: false, active: false, hidden: false }] })
    expect(conn.state.apps).toHaveLength(1)
    conn.disconnect(true)
    expect(conn.state.apps).toEqual([])
    expect(conn.state.appsLoaded).toBe(false)
  })
})

it('starts a fresh live edit after clicking the trackpad in the typing panel', async () => {
  const socket = connect()
  const { default: TrackpadView } = await import('../src/views/TrackpadView.vue')
  const { settings } = await import('../src/lib/settings')
  settings.tapAndDrag = false
  settings.liveTyping = true
  const view = mount(TrackpadView, { attachTo: document.body })
  await view.get('[aria-label="Type on the PC"]').trigger('click')
  const field = view.get('textarea')
  await field.setValue('hello')
  const pad = view.get('.trackpad')
  pad.element.setPointerCapture = () => {}
  for (const event of ['pointerdown', 'pointerup']) {
    await pad.trigger(event, { pointerId: 1, pointerType: 'touch', clientX: 50, clientY: 50 })
  }
  expect(socket.sent.at(-1)).toMatchObject({ t: 'button', op: 'click' })
  expect(field.element.value).toBe('')
  await field.setValue('next')
  expect(socket.sent.at(-1)).toMatchObject({ t: 'edit', delete: 0, insert: 'next' })
})

it('keeps live history while scrolling and resets it when a drag starts', async () => {
  connect()
  const { default: Composer } = await import('../src/components/Composer.vue')
  const view = mount(Composer)
  const field = view.get('textarea')
  await field.setValue('hello')
  conn.send({ t: 'displayTouch', id: 1, op: 'scrollStart', x: 0.5, y: 0.5 })
  conn.send({ t: 'displayTouch', id: 1, op: 'end', x: 0.5, y: 0.6 })
  await view.vm.$nextTick()
  expect(field.element.value).toBe('hello')
  conn.send({ t: 'button', op: 'down', button: 'left' })
  await view.vm.$nextTick()
  expect(field.element.value).toBe('')
})
