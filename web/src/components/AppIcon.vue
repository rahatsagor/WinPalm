<script setup lang="ts">
import { AppWindow, Calculator, FileText, FolderOpen, Globe, Settings, SquareTerminal } from '@lucide/vue'
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { state } from '@/lib/connection'
import { appIcon, loadAppIcon } from '@/lib/icons'

const props = withDefaults(defineProps<{ id: string; size?: number }>(), { size: 48 })
const failed = ref(false)
const src = ref<string>()
const placeholder = ref<HTMLElement>()
type Wanted = { id: string; size: number; key: string }
const waiting = ref<Wanted | null>(null)
let observer: IntersectionObserver | undefined

function stopObserving() {
  observer?.disconnect()
  observer = undefined
}

function load({ id, size, key }: Wanted) {
  const current = () => props.id === id && props.size === size && state.sessionKey === key
  loadAppIcon(id, size).then(
    (url) => {
      if (current()) src.value = url
    },
    () => {
      if (current()) failed.value = true
    },
  )
}

// A failed icon is tried again when the app list changes. Icons are only
// requested near the viewport, so a long Start menu doesn't extract them all.
watch(
  () => [props.id, props.size, state.sessionKey, state.apps] as const,
  ([id, size, key]) => {
    stopObserving()
    failed.value = false
    src.value = undefined
    waiting.value = null
    if (!id || !key) return
    src.value = appIcon(id, size)
    if (src.value) return
    const wanted = { id, size, key }
    if (typeof IntersectionObserver === 'undefined') load(wanted)
    else waiting.value = wanted
  },
  { immediate: true },
)

watch(
  [placeholder, waiting],
  ([element, wanted]) => {
    stopObserving()
    if (!element || !wanted) return
    observer = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return
        stopObserving()
        waiting.value = null
        load(wanted)
      },
      { rootMargin: '256px' },
    )
    observer.observe(element)
  },
  { flush: 'post' },
)

onBeforeUnmount(stopObserving)

// Useful even when an app has no Windows icon, is on a disconnected drive,
// or is one of Windows' protocol-only built-ins.
const builtins = {
  'builtin:explorer': { icon: FolderOpen, color: '#e5a323' },
  'builtin:browser': { icon: Globe, color: '#168dcc' },
  'builtin:terminal': { icon: SquareTerminal, color: '#749b87' },
  'builtin:notepad': { icon: FileText, color: '#42a5e4' },
  'builtin:calculator': { icon: Calculator, color: '#858eda' },
  'builtin:settings': { icon: Settings, color: '#8495ab' },
}
const fallback = computed(() => builtins[props.id as keyof typeof builtins] ?? {
  icon: AppWindow,
  color: ['#428ed3', '#9d77d5', '#3b9c87', '#c47c4d', '#c96792'][Math.abs([...props.id].reduce((hash, c) => Math.imul(hash, 31) + c.charCodeAt(0) | 0, 0)) % 5]!,
})
</script>

<template>
  <img
    v-if="!failed && src"
    :src="src"
    :width="size"
    :height="size"
    alt=""
    loading="lazy"
    decoding="async"
    draggable="false"
    class="pointer-events-none object-contain select-none"
    @error="failed = true"
  />
  <span v-else-if="!failed && id && state.sessionKey" ref="placeholder" class="shrink-0" :style="{ width: `${size}px`, height: `${size}px` }" />
  <span v-else class="grid shrink-0 place-items-center rounded-[22%]" :style="{ width: `${size}px`, height: `${size}px`, color: fallback.color, background: `color-mix(in srgb, ${fallback.color} 16%, var(--surface-2))` }">
    <component :is="fallback.icon" :size="size * 0.6" :stroke-width="1.65" />
  </span>
</template>
