(() => {
  function durationQueue(read) {
    const cache = new Map()
    const identity = row => JSON.stringify([row.path, row.size, row.modifiedMs])
    let current = null
    let workers = 0

    async function worker() {
      workers++
      try {
        while (current && current.index < current.rows.length) {
          const job = current
          const row = job.rows[job.index++]
          const key = identity(row)
          let result = cache.get(key)
          if (!result) {
            result = Promise.resolve(read(row.path)).catch(() => null)
            cache.set(key, result)
          }
          const duration = await result
          if ((!duration || row.modifiedMs == null) && cache.get(key) === result) cache.delete(key)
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
        current = { rows, render, index: 0, finish }
        // Running readers take their next job from the newest generation only.
        while (workers < 3 && current.index < rows.length) void worker()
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
        const { source, queueRevision } = current()
        if (request !== generation || source !== value.source || queueRevision !== value.queueRevision) return
        apply(value)
      }
    }
  }

  window.vitalityLibrary = { durationQueue, snapshots }
})()
