<script setup lang="ts">
import { AppWindow, Calculator, FileText, FolderOpen, Globe, Settings, SquareTerminal } from '@lucide/vue'
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { state } from '@/lib/connection'
import { appIcon, loadAppIcon, observeIcon } from '@/lib/icons'

const props = withDefaults(defineProps<{ id: string; size?: number; lazy?: boolean }>(), { size: 48, lazy: false })
const root = ref<HTMLElement>()
const src = ref<string>()
const failed = ref(false)
const visible = ref(!props.lazy)
let stopObserving: (() => void) | undefined
let loadGeneration = 0

watch(root, (el) => {
  stopObserving?.()
  stopObserving = undefined
  if (!props.lazy || !el) return
  stopObserving = observeIcon(el, (seen) => {
    if (seen) {
      visible.value = true
      stopObserving?.()
      stopObserving = undefined
    }
  })
}, { flush: 'post' })

watch(() => [props.id, props.size, props.lazy, visible.value, state.sessionKey] as const, ([id, size, lazy, seen, sessionKey]) => {
  const current = ++loadGeneration
  failed.value = false
  if (!id || !sessionKey) {
    src.value = undefined
    return
  }
  const cached = appIcon(id, size)
  if (cached) {
    src.value = cached
    return
  }
  src.value = undefined
  if (lazy && !seen) return
  void loadAppIcon(id, size)
    .then((url) => {
      if (current === loadGeneration) src.value = url
    })
    .catch(() => {
      if (current === loadGeneration) failed.value = true
    })
}, { immediate: true })

onBeforeUnmount(() => {
  loadGeneration++
  stopObserving?.()
})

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
  <span ref="root" class="inline-grid shrink-0 place-items-center" :style="{ width: `${size}px`, height: `${size}px` }">
    <img
      v-if="src && !failed"
      :src="src"
      :width="size"
      :height="size"
      alt=""
      decoding="async"
      draggable="false"
      class="pointer-events-none size-full object-contain select-none"
      @error="failed = true"
    />
    <span v-else class="grid size-full place-items-center rounded-[22%]" :style="{ color: fallback.color, background: `color-mix(in srgb, ${fallback.color} 16%, var(--surface-2))` }">
      <component :is="fallback.icon" :size="size * 0.6" :stroke-width="1.65" />
    </span>
  </span>
</template>
