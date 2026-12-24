/// What Yonda asks of a page: what is at a point, how to find it again, and where it and the
/// places an agent marked have gone since. It runs in a world of its own, changes nothing in
/// the page but how far it is scrolled, and the page cannot see it.
enum PageScript {
    static let world = "yonda"

    static let source = """
        (() => {
          let chosen = null
          const box = (element) => {
            const { x, y, width, height } = element.getBoundingClientRect()
            return { x, y, width, height }
          }
          const only = (selector) => {
            try { return document.querySelectorAll(selector).length === 1 } catch { return false }
          }
          // The shortest description that finds this element and no other.
          const selector = (element) => {
            if (element.id && only('#' + CSS.escape(element.id))) return '#' + CSS.escape(element.id)
            const name = element.localName
            for (const attribute of ['data-testid', 'data-test', 'name', 'aria-label']) {
              const value = element.getAttribute(attribute)
              const candidate = `${CSS.escape(name)}[${attribute}=${JSON.stringify(value)}]`
              if (value && only(candidate)) return candidate
            }
            const parent = element.parentElement
            if (!parent) return CSS.escape(name)
            const alike = [...parent.children].filter((child) => child.localName === name)
            const place = alike.length > 1 ? `:nth-of-type(${alike.indexOf(element) + 1})` : ''
            return `${selector(parent)} > ${CSS.escape(name)}${place}`
          }
          const words = (element) => {
            const said = element.innerText || element.getAttribute('aria-label') || element.getAttribute('alt')
              || element.getAttribute('title') || element.getAttribute('placeholder') || ''
            const line = said.replace(/\\s+/g, ' ').trim()
            return line.length > 80 ? line.slice(0, 79) + '…' : line
          }
          const tell = (what) => webkit.messageHandlers.yonda.postMessage(what)
          const moved = () => {
            if (chosen) tell({ chosen: chosen.isConnected ? box(chosen) : null })
            stir()
          }

          // MARK: The places an agent marked

          let marks = []
          let told = ''
          // What has been scrolled, for another version of the page to be scrolled alike.
          const scrolled = new Set()
          const isShown = (element) => {
            const { width, height } = extent(element)
            return width > 0 && height > 0 && getComputedStyle(element).visibility !== 'hidden'
          }
          // An element without a box of its own is where what is in it is.
          const extent = (element) => {
            const own = element.getBoundingClientRect()
            if (own.width > 0 && own.height > 0) return own
            const inside = document.createRange()
            inside.selectNodeContents(element)
            return inside.getBoundingClientRect()
          }
          // The first that can be seen. A page may have one for narrow windows and one for wide.
          const find = (mark) => {
            try {
              if (mark.element?.isConnected && mark.element.matches(mark.selector) && isShown(mark.element)) return mark.element
              mark.element = [...document.querySelectorAll(mark.selector)].find(isShown) ?? null
            } catch { mark.element = null }
            return mark.element
          }
          // Whether something that stays in place while the page scrolls is over this point.
          const isOver = (element, x, y) => {
            const hit = document.elementFromPoint(x, y)
            if (!hit || element.contains(hit) || hit.contains(element)) return false
            for (let up = hit; up && !up.contains(element); up = up.parentElement)
              if (['fixed', 'sticky'].includes(getComputedStyle(up).position)) return true
            return false
          }
          // The part of the window an element can be seen in: what it scrolls in, without what
          // is stuck over it. Null if it is wholly under that.
          const opening = (element, { left, right, top, bottom }) => {
            const open = { left: -1e5, right: 1e5, top: -1e5, bottom: 1e5 }
            let position = getComputedStyle(element).position
            for (let up = element.parentElement; up && up !== document.body && up !== document.documentElement; up = up.parentElement) {
              if (position === 'fixed') break
              const style = getComputedStyle(up)
              if (position === 'absolute' && style.position === 'static' && style.transform === 'none') continue
              const around = up.getBoundingClientRect()
              if (style.overflowX !== 'visible') {
                open.left = Math.max(open.left, around.left)
                open.right = Math.min(open.right, around.right)
              }
              if (style.overflowY !== 'visible') {
                open.top = Math.max(open.top, around.top)
                open.bottom = Math.min(open.bottom, around.bottom)
              }
              position = style.position
            }
            left = Math.max(left, open.left, 0)
            right = Math.min(right, open.right, innerWidth)
            top = Math.max(top, open.top, 0)
            bottom = Math.min(bottom, open.bottom, innerHeight)
            if (right <= left || bottom <= top) return open
            const isUnder = (y) => [0.25, 0.5, 0.75].every((part) => isOver(element, left + (right - left) * part, y))
            const edge = (covered, free) => {
              while (Math.abs(covered - free) > 1) {
                const middle = (covered + free) / 2
                if (isUnder(middle)) covered = middle; else free = middle
              }
              return free
            }
            const [first, middle, last] = [top + 1, (top + bottom) / 2, bottom - 1]
            const [above, below] = [isUnder(first), isUnder(last)]
            if (above && below && isUnder(middle)) return null
            if (above) open.top = edge(first, below ? middle : last)
            if (below) open.bottom = edge(last, above ? middle : first)
            return open
          }
          const spot = (mark) => {
            const element = find(mark)
            if (!element) return null
            const { left, top, right, bottom } = extent(element)
            const open = opening(element, { left, top, right, bottom })
            return {
              x: left, y: top, width: right - left, height: bottom - top,
              open: open && { x: open.left, y: open.top, width: Math.max(0, open.right - open.left), height: Math.max(0, open.bottom - open.top) },
            }
          }
          const look = () => {
            const spots = marks.map(spot)
            const now = JSON.stringify(spots)
            if (now === told) return false
            told = now
            tell({ marks: spots })
            return true
          }
          // They are followed in every frame while anything moves, and looked at now and then
          // when nothing seems to: a page can change without a sign.
          let until = 0
          let isFollowing = false
          const follow = () => {
            if (look()) until = performance.now() + 400
            isFollowing = performance.now() < until
            if (isFollowing) requestAnimationFrame(follow)
          }
          const stir = () => {
            if (!marks.length) return
            until = performance.now() + 400
            if (isFollowing) return
            isFollowing = true
            requestAnimationFrame(follow)
          }
          setInterval(() => { if (marks.length && look()) stir() }, 250)
          const changes = new MutationObserver(stir)
          for (const sign of ['transitionrun', 'animationstart', 'load', 'toggle']) addEventListener(sign, stir, { capture: true, passive: true })

          addEventListener('scroll', (event) => {
            scrolled.add(event.target === document ? document.scrollingElement : event.target)
            moved()
          }, { capture: true, passive: true })
          addEventListener('resize', moved)

          const isBare = ({ x, y, width, height }) => {
            for (let down = y + 3; down < y + height; down += 9)
              for (let along = x + 3; along < x + width; along += 14) {
                const hit = document.elementFromPoint(along, down)
                if (!hit || hit.closest('a, button, input, select, textarea, img, svg, video, canvas')) return false
                for (const child of hit.childNodes) {
                  if (child.nodeType !== Node.TEXT_NODE || !child.data.trim()) continue
                  const text = document.createRange()
                  text.selectNodeContents(child)
                  for (const line of text.getClientRects())
                    if (along > line.left - 14 && along < line.right + 14 && down > line.top - 5 && down < line.bottom + 5) return false
                }
              }
            return true
          }
          const canScroll = (element) => {
            const isPage = element === document.scrollingElement
            const styles = isPage ? [document.documentElement, document.body].map((part) => getComputedStyle(part).overflowY) : [getComputedStyle(element).overflowY]
            if (styles.some((overflow) => isPage ? ['hidden', 'clip'].includes(overflow) : !['auto', 'scroll'].includes(overflow))) return false
            return element.scrollHeight > element.clientHeight + 1
          }
          // Brings an element into the middle of what it scrolls in, and that into the middle of
          // the window. What the page does not let the person scroll is left alone: they could
          // not scroll it back.
          const bring = (element, below, isSmooth) => {
            const start = extent(element)
            let [top, height] = [start.top, start.height]
            for (let up = element.parentElement; up; up = up.parentElement) {
              const isPage = up === document.scrollingElement
              if (getComputedStyle(element).position === 'fixed' || !canScroll(up)) continue
              const around = isPage ? { top: 0, bottom: innerHeight } : up.getBoundingClientRect()
              const from = Math.max(around.top, 0)
              const room = Math.min(around.bottom, innerHeight - below) - from
              // Of what is taller than its window, the start.
              const wanted = height < room - 80 ? from + (room - height) / 2 : from + 80
              const before = up.scrollTop
              const after = Math.min(Math.max(before + top - wanted, 0), up.scrollHeight - up.clientHeight)
              up.scrollTo({ top: after, behavior: isSmooth ? 'smooth' : 'instant' })
              top -= after - before
            }
          }
          globalThis.yonda = {
            at: (x, y) => {
              const element = document.elementFromPoint(x, y)
              return element && box(element)
            },
            choose: (x, y) => {
              chosen = document.elementFromPoint(x, y)
              return chosen && { ...box(chosen), selector: selector(chosen), element: chosen.localName, text: words(chosen) }
            },
            forget: () => { chosen = null },
            mark: (selectors) => {
              marks = selectors.map((selector) => ({ selector, element: null }))
              told = ''
              changes.disconnect()
              if (!marks.length) return
              changes.observe(document, { subtree: true, childList: true, attributes: true, characterData: true })
              look()
              stir()
            },
            // Scrolls to a mark, unless all of it can be seen, or some, if that is enough.
            bring: (index, below, isSmooth, isSomeEnough) => {
              const mark = marks[index]
              const element = mark && find(mark)
              if (!element) return
              const { left, top, right, bottom } = extent(element)
              const open = opening(element, { left, top, right, bottom })
              const [first, last] = open ? [Math.max(open.top, 0), Math.min(open.bottom, innerHeight - below)] : [0, 0]
              const isClear = isSomeEnough
                ? Math.min(bottom, last) - Math.max(top, first) >= Math.min(bottom - top, 60)
                : top >= first && bottom <= last
              if (!isClear) bring(element, below, isSmooth)
              stir()
            },
            // Which of these parts of the window have nothing in them that a note would hide.
            bare: (parts) => ({ bare: parts.map((part) => !part || isBare(part)) }),
            scrolled: () => ({
              places: [...scrolled].filter((element) => element?.isConnected).map((element) => ({
                selector: element === document.scrollingElement ? '' : selector(element), x: element.scrollLeft, y: element.scrollTop,
              })),
            }),
            scroll: (places) => {
              for (const { selector, x, y } of places) {
                const element = selector ? document.querySelector(selector) : document.scrollingElement
                element?.scrollTo({ left: x, top: y, behavior: 'instant' })
              }
            },
            // Which of these parts of the window have something in them that can be used.
            busy: (parts) => ({
              busy: parts.map(({ x, y, width, height }) => {
                for (let down = y + 6; down < y + height; down += 14)
                  for (let along = x + 6; along < x + width; along += 18) {
                    const element = document.elementFromPoint(along, down)
                    if (!element || element.getBoundingClientRect().height > innerHeight / 2) continue
                    if (element.closest('a, button, input, select, textarea, summary, [role=button], [role=link], [role=tab], [contenteditable]')
                      || getComputedStyle(element).cursor === 'pointer') return true
                  }
                return false
              }),
            }),
            tall: () => {
                // A page that forbids scrolling has no end to keep clear, however tall it is.
                const fixed = [document.documentElement, document.body].some(
                    (part) => part && ["hidden", "clip"].includes(getComputedStyle(part).overflowY));
                return { height: fixed ? 0 : document.scrollingElement?.scrollHeight ?? 0 };
            },
            seen: () => ({ path: location.pathname + location.search + location.hash, width: innerWidth, height: innerHeight }),
          }
        })()
        """
}
