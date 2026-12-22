/// What Yonda asks of a page: what is at a point, how to find it again, and where it has gone
/// since. It runs in a world of its own, changes nothing in the page, and the page cannot
/// see it.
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
          const moved = () => {
            if (chosen) webkit.messageHandlers.yonda.postMessage(chosen.isConnected ? box(chosen) : null)
          }
          addEventListener('scroll', moved, { capture: true, passive: true })
          addEventListener('resize', moved)
          // Something may be about to look different.
          let scroller = null
          const stirred = (event) => {
            // The page itself, or a part of it that reaches its upper edge.
            const part = event.target === document ? document.scrollingElement : event.target
            if (event.type === 'scroll' && part?.getBoundingClientRect && (part === document.scrollingElement || part.getBoundingClientRect().top < 1)) scroller = part
            webkit.messageHandlers.yonda.postMessage({ scrolled: (scroller?.scrollTop ?? 0) > 0 })
          }
          for (const event of ['scroll', 'resize', 'load', 'click', 'keyup', 'transitionrun', 'transitionend', 'animationstart', 'animationend'])
            addEventListener(event, stirred, { capture: true, passive: true })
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
            // Whether something that can be used is in the lowest `height` points of the window.
            busy: (height) => {
              for (let y = innerHeight - 6; y > innerHeight - height; y -= 14)
                for (let x = 10; x < innerWidth; x += 18) {
                  const element = document.elementFromPoint(x, y)
                  if (!element || element.getBoundingClientRect().height > innerHeight / 2) continue
                  if (element.closest('a, button, input, select, textarea, summary, [role=button], [role=link], [role=tab], [contenteditable]')
                    || getComputedStyle(element).cursor === 'pointer') return { busy: true }
                }
              return { busy: false }
            },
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
