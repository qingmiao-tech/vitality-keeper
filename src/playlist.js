(() => {
  function createPlaylist({ t, readSnapshot, getConfig, syncConfig, save, choose, selectSource, showError, setCount, setIssue, formatDuration, mediaUrl }) {
    const panel = document.getElementById('tab-media')
    const list = document.getElementById('video-playlist')
    const preview = document.getElementById('next-video-preview')
    const pathDisplay = document.getElementById('video-source-path-display')
    const message = document.getElementById('playlist-message')
    const gate = window.vitalityLibrary.snapshots()
    const probes = window.vitalityLibrary.durationQueue(readDuration)
    const rows = new Map()
    let snapshot = null
    let pending = false
    let changes = null
    let sortable = null
    let dirty = true
    let generation = 0

    const active = () => !document.hidden && panel.style.display !== 'none'
    const filename = path => path.split(/[\\/]/).pop() || path
    const issueKey = issue => ({
      missing: 'media.missing', unavailable: 'media.unavailable', empty: 'media.noneMatched',
      allDisabled: 'media.allDisabled', noSource: 'media.noSourcePlaylist'
    })[issue]

    function readDuration(path) {
      return new Promise(resolve => {
        const video = document.createElement('video')
        const finish = duration => {
          clearTimeout(timeout)
          video.onloadedmetadata = video.onerror = null
          video.removeAttribute('src')
          video.load()
          resolve(duration)
        }
        const timeout = setTimeout(() => finish(null), 8000)
        video.preload = 'metadata'
        video.onloadedmetadata = () => finish(Number.isFinite(video.duration) && video.duration > 0 ? video.duration : null)
        video.onerror = () => finish(null)
        video.src = mediaUrl(path)
      })
    }

    function renderDuration(row, duration) {
      if (!row.element.isConnected) return
      row.duration.textContent = duration ? formatDuration(duration) : t('common.retry')
      row.duration.disabled = Boolean(duration)
      row.duration.classList.toggle('failed', !duration)
      if (!duration) row.duration.setAttribute('aria-label', t('media.durationRetry', { filename: filename(row.path) }))
      else row.duration.removeAttribute('aria-label')
    }

    function mark(path, selected) {
      const row = rows.get(path)
      if (!row) return
      row.element.classList.toggle('is-next', selected)
      row.button.classList.toggle('playlist-badge', selected)
      row.button.textContent = t(selected ? 'media.nextVideoBadge' : 'media.setAsNext')
      row.button.setAttribute('aria-label', selected ? t('media.nextVideoBadge') + ' · ' + filename(path) : t('media.nextAria', { filename: filename(path) }))
      row.button.setAttribute('aria-disabled', String(selected || !row.enabled.checked))
      row.button.disabled = !row.enabled.checked
    }

    function previewNext(path) {
      if (snapshot.nextVideoPath !== path) mark(snapshot.nextVideoPath, false)
      snapshot.nextVideoPath = path
      mark(path, true)
      preview.textContent = path ? filename(path) : t('media.nextVideoEmpty')
      preview.title = path || ''
    }

    function makeRow(path, index) {
      const name = filename(path)
      const element = document.createElement('li')
      element.className = 'playlist-item'
      element.dataset.path = path
      const handle = document.createElement('button')
      handle.type = 'button'
      handle.className = 'drag-handle'
      handle.textContent = '⠿'
      handle.title = t('media.reorder', { filename: name })
      handle.setAttribute('aria-label', handle.title)
      handle.setAttribute('aria-keyshortcuts', 'Alt+ArrowUp Alt+ArrowDown')
      const enabled = document.createElement('input')
      enabled.type = 'checkbox'
      enabled.checked = snapshot.enabled.has(path)
      enabled.setAttribute('aria-label', t('media.videoEnabledAria', { filename: name }))
      const title = document.createElement('span')
      title.className = 'playlist-title'
      title.textContent = name
      title.title = path
      title.dir = 'auto'
      const duration = document.createElement('button')
      duration.type = 'button'
      duration.className = 'playlist-duration'
      duration.disabled = true
      duration.textContent = '…'
      const button = document.createElement('button')
      button.type = 'button'
      button.className = 'playlist-next-button'
      element.append(handle, enabled, title, duration, button)
      const row = { path, element, enabled, button, duration, ...snapshot.files[index] }
      rows.set(path, row)
      mark(path, false)
      return row
    }

    function render(value) {
      const scrollTop = list.scrollTop
      const focused = document.activeElement
      const previousRow = focused?.closest('.playlist-item')
      const focusIndex = previousRow && Array.from(previousRow.children).indexOf(focused)
      snapshot = { ...value, enabled: new Set(value.playableVideos) }
      dirty = false
      setIssue(value.issue)
      setCount(value.videos.length)
      pathDisplay.textContent = value.source || t('media.noSource')
      pathDisplay.title = value.source
      message.textContent = issueKey(value.issue) ? t(issueKey(value.issue)) : ''
      rows.clear()
      const fragment = document.createDocumentFragment()
      value.videos.forEach((path, i) => fragment.appendChild(makeRow(path, i).element))
      list.replaceChildren(fragment)
      list.hidden = !rows.size
      previewNext(value.nextVideoPath)
      if (previousRow) rows.get(previousRow.dataset.path)?.element.children[focusIndex]?.focus({ preventScroll: true })
      list.scrollTop = scrollTop
      if (active()) void probes.start([...rows.values()], renderDuration)
    }

    function suspend() {
      generation++
      gate.cancel()
      probes.cancel()
      list.removeAttribute('aria-busy')
    }

    async function refresh(canResync = true) {
      suspend()
      const token = generation
      dirty = true
      if (!active()) return
      list.setAttribute('aria-busy', 'true')
      if (!snapshot || snapshot.source !== getConfig().videoSource) {
        rows.clear()
        list.replaceChildren()
        preview.textContent = t('media.loadingMetadata')
        message.textContent = ''
      }
      try {
        const result = await gate.load(readSnapshot, () => {
          const { videoSource, queueRevision } = getConfig()
          return { source:videoSource, queueRevision }
        }, render)
        if (token !== generation) return
        if (result === 'mismatch') {
          if (!canResync) {
            message.textContent = t('media.staleQueue')
            showError('media.staleQueue')
            return
          }
          await syncConfig()
          if (token === generation && active()) await refresh(false)
        }
      } catch (error) {
        if (token !== generation) return
        message.textContent = t('media.readError')
        showError(error)
      } finally {
        if (token === generation) list.removeAttribute('aria-busy')
      }
    }

    function applyCursor(config) {
      if (dirty || !snapshot || snapshot.source !== config.videoSource || !rows.has(config.nextVideoPath)) return false
      snapshot.queueRevision = config.queueRevision
      previewNext(config.nextVideoPath)
      return true
    }

    async function mutate(operation, cursorOnly = false) {
      if (pending) return
      const was = snapshot
      pending = true
      sortable?.option('disabled', true)
      list.setAttribute('aria-busy', 'true')
      try {
        const next = await operation()
        if (!next) return
        if (!cursorOnly || was !== snapshot || !applyCursor(next)) await refresh()
      } catch (error) {
        showError(error)
        await refresh()
      } finally {
        pending = false
        sortable?.option('disabled', false)
        list.removeAttribute('aria-busy')
        if (changes) {
          const latest = changes
          changes = null
          if (!snapshot || latest.queueRevision > snapshot.queueRevision) changed(latest)
        }
      }
    }

    function changed(event) {
      if (pending) {
        if (!changes || event.queueRevision > changes.queueRevision) changes = event
        return
      }
      if (snapshot && event.queueRevision <= snapshot.queueRevision) return
      if (event.libraryChanged || !applyCursor(getConfig())) void refresh()
    }

    async function moved(element, index) {
      const order = Array.from(list.children, item => item.dataset.path)
      const patch = { customVideoOrder: order }
      if (snapshot.enabled.has(element.dataset.path)) patch.nextVideoPath = element.dataset.path
      await mutate(() => save(patch, snapshot.queueRevision))
      const handle = rows.get(element.dataset.path)?.element.querySelector('.drag-handle')
      if (handle && active()) {
        handle.focus({ preventScroll: true })
        handle.scrollIntoView({ block: 'nearest' })
        if (!snapshot.issue && list.children[index]?.dataset.path === element.dataset.path) {
          message.textContent = t('media.rowPosition', { n: index + 1 })
        }
      }
    }

    list.addEventListener('change', event => {
      const input = event.target
      if (input.type !== 'checkbox') return
      if (pending) { input.checked = !input.checked; return }
      const path = input.closest('li').dataset.path
      const disabled = new Set(getConfig().disabledVideos)
      if (input.checked) disabled.delete(path)
      else disabled.add(path)
      void mutate(() => save({ disabledVideos: [...disabled] }, snapshot.queueRevision))
    })
    list.addEventListener('click', event => {
      const button = event.target.closest('button')
      if (!button || pending || button.getAttribute('aria-disabled') === 'true') return
      const path = button.closest('li').dataset.path
      if (button.classList.contains('playlist-duration')) {
        button.disabled = true
        void refresh()
      } else if (button.classList.contains('playlist-next-button')) {
        void mutate(() => choose(path, snapshot.queueRevision), true)
      }
    })
    list.addEventListener('keydown', event => {
      if (pending || !event.target.matches('.drag-handle') || !event.altKey) return
      if (!['ArrowUp', 'ArrowDown'].includes(event.key)) return
      event.preventDefault()
      const item = event.target.closest('li')
      const up = event.key === 'ArrowUp'
      const sibling = up ? item.previousElementSibling : item.nextElementSibling
      if (!sibling) return
      list.insertBefore(item, up ? sibling : sibling.nextElementSibling)
      void moved(item, Array.from(list.children).indexOf(item))
    })
    if (window.Sortable) {
      sortable = window.Sortable.create(list, {
        handle: '.drag-handle', animation: 150, forceFallback: true,
        fallbackTolerance: 3, ghostClass: 'sortable-ghost', chosenClass: 'sortable-chosen',
        onEnd(event) {
          if (event.newIndex !== event.oldIndex) void moved(event.item, event.newIndex)
        }
      })
    }
    for (const [id, directory] of [['btn-select-dir', true], ['btn-select-file', false]]) {
      document.getElementById(id).addEventListener('click', () => void mutate(() => selectSource(directory)))
    }
    document.getElementById('btn-refresh-library').addEventListener('click', () => void refresh())
    document.addEventListener('visibilitychange', () => {
      if (active()) void refresh()
      else suspend()
    })
    return { refresh, suspend, changed }
  }

  window.createPlaylist = createPlaylist
})()
