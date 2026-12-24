import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let connection: typeof import('../src/lib/connection')
let display: typeof import('../src/lib/screen')
let settings: typeof import('../src/lib/settings').settings

function connect() {
  connection.connect()
  lastSocket().open()
  lastSocket().receive({ ...welcome, features: { ...welcome.features, display: true, displayOriginal: true, displayTap: true } })
  return lastSocket()
}

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('RTCPeerConnection', class {})
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('winpalm.token', 'saved')
  vi.resetModules()
  connection = await import('../src/lib/connection')
  display = await import('../src/lib/screen')
  ;({ settings } = await import('../src/lib/settings'))
})

afterEach(() => {
  display.deactivateScreen()
  connection.disconnect(false)
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('DisplayView', () => {
  it('switches controls, updates preview space, and deactivates its viewer on unmount', async () => {
    const socket = connect()
    const { default: DisplayView } = await import('../src/views/DisplayView.vue')
    const view = mount(DisplayView, { attachTo: document.body })
    const listRequest = socket.sent.find(message => message.t === 'displays')!
    socket.receive({ t: 'displays', id: listRequest.id, displays: [{ id: 'main', name: 'Main display', width: 1920, height: 1080, main: true }] })
    await nextTick()

    const controls = view.find('[aria-label="Controls below the display"]')
    await controls.findAll('[role="radio"]').find(button => button.text() === 'Keyboard')!.trigger('click')
    expect(settings.displayControls).toBe('keyboard')
    expect(view.findComponent({ name: 'KeyboardView' }).exists()).toBe(true)

    await view.find('button[aria-label="Display options"]').trigger('click')
    await nextTick()
    const range = view.findComponent({ name: 'RangeRow' }).find('input[type="range"]')
    await range.setValue('0.62')
    expect(settings.displaySplit).toBe(0.62)

    view.unmount()
    expect(display.screen.active).toBe(false)
  })

  it('enters fullscreen and exits it from Escape', async () => {
    connect()
    const { default: DisplayView } = await import('../src/views/DisplayView.vue')
    const view = mount(DisplayView, { attachTo: document.body })
    display.screen.status = 'live'
    await nextTick()

    await view.find('button[aria-label="Fullscreen display"]').trigger('click')
    expect(view.findAll('button').some(button => button.text().includes('Exit'))).toBe(true)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await nextTick()
    expect(view.findAll('button').some(button => button.text().includes('Exit'))).toBe(false)
    view.unmount()
  })
})

class PreviewPeer extends EventTarget {
  static all: PreviewPeer[] = []
  connectionState = 'connected'
  iceGatheringState = 'complete'
  closed = false
  localDescription = { type: 'offer', sdp: 'v=0' }
  constructor() { super(); PreviewPeer.all.push(this) }
  addTransceiver() {}
  createDataChannel() { return { readyState: 'connecting', close() {} } }
  async createOffer() { return this.localDescription }
  async setLocalDescription(desc: { type: string; sdp: string }) { this.localDescription = desc }
  async setRemoteDescription() {}
  close() { this.closed = true }
}

const findBtn = (view: VueWrapper, text: string) => view.findAll('button').find((b) => b.text().includes(text))!

describe('floating and direct touch display', () => {
  beforeEach(() => {
    PreviewPeer.all = []
    vi.stubGlobal('RTCPeerConnection', PreviewPeer)
    vi.stubGlobal('fetch', () => Promise.reject(new Error('offline')))
    vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
    Object.defineProperty(document, 'fullscreenEnabled', { configurable: true, value: false })
  })

  async function mountViewer() {
    const socket = connect()
    const { default: DisplayView } = await import('../src/views/DisplayView.vue')
    const view = mount(DisplayView, { attachTo: document.body })
    display.screen.displays = [{ id: 'primary', name: 'Test display', width: 1920, height: 1080, main: true }]
    settings.displayId = 'primary'
    await display.startViewing()
    display.screen.status = 'live'
    await nextTick()
    return { socket, view }
  }

  it('pins preview across tabs, moves corner, enters fullscreen and stops cleanly', async () => {
    connect()
    const { default: App } = await import('../src/App.vue')
    const { default: DisplayView } = await import('../src/views/DisplayView.vue')
    settings.tab = 'display'
    settings.displayId = 'primary'
    vi.spyOn(connection, 'connect').mockImplementation(() => {})
    const app = mount(App, { attachTo: document.body, global: { stubs: { ConnectView: true } } })
    try {
      await flushPromises()
      const dv = app.getComponent(DisplayView)
      display.screen.displays = [{ id: 'primary', name: 'Test display', width: 1920, height: 1080, main: true }]
      await display.startViewing()
      display.screen.status = 'live'
      await nextTick()
      const video = dv.get('video').element
      await dv.get('button[aria-label="Keep preview on other tabs"]').trigger('click')
      settings.tab = 'deck'
      await flushPromises()
      expect(app.get('[aria-label="Floating PC display"]').get('video').element).toBe(video)
      const panel = app.getComponent(DisplayView).element as HTMLElement
      const start = panel.style.transform
      await app.get('button[aria-label="Move floating preview"]').trigger('click')
      expect(panel.style.transform).not.toBe(start)
      await app.get('button[aria-label="Stop floating preview"]').trigger('click')
      expect(app.findComponent(DisplayView).exists()).toBe(false)
      expect(PreviewPeer.all[0]!.closed).toBe(true)
    } finally {
      app.unmount()
    }
  })

  it('maps rotated fullscreen taps to unrotated PC coordinates and resets rotation on exit', async () => {
    let resize!: ResizeObserverCallback
    vi.stubGlobal('ResizeObserver', class {
      constructor(cb: ResizeObserverCallback) { resize = cb }
      observe() {}
      disconnect() {}
    })
    const { socket, view } = await mountViewer()
    try {
      await view.get('[aria-label="Fullscreen display"]').trigger('click')
      const video = view.get('video').element as HTMLVideoElement
      const preview = video.parentElement!
      const bounds = new DOMRect(10, 20, 240, 400)
      Object.defineProperties(preview, { clientWidth: { value: bounds.width }, clientHeight: { value: bounds.height } })
      Object.defineProperties(video, { videoWidth: { value: 400 }, videoHeight: { value: 200 } })
      vi.spyOn(preview, 'getBoundingClientRect').mockReturnValue(bounds)
      vi.spyOn(preview, 'setPointerCapture').mockImplementation(() => {})
      resize([{ target: preview, contentRect: bounds, borderBoxSize: [], contentBoxSize: [], devicePixelContentBoxSize: [] }], {} as ResizeObserver)
      await view.get('video').trigger('loadedmetadata')
      await view.get('[aria-label="Rotate display right"]').trigger('click')
      expect(video.style.width).toBe('400px')
      expect(video.style.height).toBe('240px')
      const ptr = (type: string, x: number, y: number) => preview.dispatchEvent(new PointerEvent(type, { button: 0, clientX: x, clientY: y, pointerId: 1 }))
      ptr('pointerdown', 180, 120); ptr('pointerup', 180, 120)
      await findBtn(view, 'Exit').trigger('click')
      expect(view.find('[aria-label="Rotate display left"]').exists()).toBe(false)
      expect(video.style.width).toBe('')
      expect(socket.sent.filter(m => m.t === 'displayTap').map(m => [m.x, m.y])).toEqual([[0.25, 0.25]])
    } finally {
      view.unmount()
    }
  })

  it('reports Windows input block message when permission is lost while touching fullscreen', async () => {
    const { view } = await mountViewer()
    try {
      await view.get('[aria-label="Fullscreen display"]').trigger('click')
      const video = view.get('video').element as HTMLVideoElement
      const preview = video.parentElement!
      Object.defineProperties(video, { videoWidth: { value: 400 }, videoHeight: { value: 200 } })
      vi.spyOn(preview, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 400, 200))
      vi.spyOn(preview, 'setPointerCapture').mockImplementation(() => {})
      await view.get('video').trigger('loadedmetadata')
      connection.state.features.permission = false
      await nextTick()
      preview.dispatchEvent(new PointerEvent('pointerdown', { button: 0, clientX: 100, clientY: 100, pointerId: 1 }))
      preview.dispatchEvent(new PointerEvent('pointerup', { button: 0, clientX: 100, clientY: 100, pointerId: 1 }))
      await nextTick()
      expect(view.get('[aria-label="Fullscreen PC display"]').text()).toContain('Windows is blocking remote input')
    } finally {
      view.unmount()
    }
  })
})
