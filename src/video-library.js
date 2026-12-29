(() => {
  function durationQueue(read) {
    const cache = new Map()
    const pending = new Map()
    const identity = row => JSON.stringify([row.path, row.size, row.modifiedMs])
    let current = null
    let workers = 0

    async function probe(path) {
      try { return await read(path) } catch { return null }
    }

    async function worker() {
      workers++
      try {
        while (current && current.index < current.rows.length) {
          const job = current
          const row = job.rows[job.index++]
          const key = identity(row)
          let duration = cache.get(key)
          if (duration === undefined) {
            // A -> B -> A may return to the same file before the first probe
            // resolves. Only settled metadata belongs to the prunable cache.
            const request = pending.get(key) || probe(row.path)
            pending.set(key, request)
            duration = await request
            if (pending.get(key) === request) pending.delete(key)
            if (duration && row.modifiedMs != null && current?.wanted.has(key)) cache.set(key, duration)
          }
          if (current === job) job.render(row, duration)
        }
      } finally {
        workers--
        if (!workers && current) {
          current.finish()
          current = null
        }
      }
    }

    function cancel() {
      current?.finish()
      current = null
    }

    function start(rows, render) {
      cancel()
      const wanted = new Set(rows.map(identity))
      for (const key of cache.keys()) if (!wanted.has(key)) cache.delete(key)
      if (!rows.length) return Promise.resolve()
      return new Promise(finish => {
        current = { rows, render, index: 0, finish, wanted }
        // Running readers take their next job from the newest generation only.
        while (current && workers < 3 && current.index < rows.length) void worker()
      })
    }

    return { start, cancel }
  }

  function snapshots() {
    let generation = 0
    return {
      cancel() { generation++ },
      async load(read, current, apply) {
        const request = ++generation
        let value
        try {
          value = await read()
        } catch (error) {
          if (request === generation) throw error
          return
        }
        if (request !== generation) return
        const { source, queueRevision } = current()
        if (source !== value.source || queueRevision !== value.queueRevision) return 'mismatch'
        apply(value)
        return 'applied'
      }
    }
  }

  window.vitalityLibrary = { durationQueue, snapshots }
})()
