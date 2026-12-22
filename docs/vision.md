# Yonda's vision

*The story keeps writing itself. Come back for the next line.*

You ask a coding agent to make a sidebar feel lighter and step away. By the
time you pick up another Mac, the change is ready. You try the sidebar in
your browser, open the agent's window and type, “Keep the way it opens.
Make it close a little faster.”

The name Yonda plays on two Japanese expressions. *Yonda?* can mean
“Did you call me?” and *yonda* can mean “I read it.” In this story, both
lines belong to you. You step away as the author of a request. When the
work needs your judgment, you come back as the first reader of the result.
Trying what the agent built tells you what to write next.

You should not have to keep checking whether it is time to come back. The agent knows when
it has something for you to try and a question only you can answer. **The agent calls, and
answering the call puts you in front of the result.**

## The moment that matters

A message saying “done” cannot tell you whether the sidebar feels right.
Trying it takes a few seconds. Finding the right machine, build, browser
tab and conversation can take much longer.

**Make it as easy to try the result as it was to ask for the change.**
Keep the project, tools and running work where they are. Bring just enough
of that work to the developer to make the next decision.

## How we choose what to build

- **Go straight to the result.** Start with the developer's existing SSH
  setup. For a web app, bring the live page into a local browser. For a
  native app, bring the relevant window. A server can have something worth
  trying even when it has no desktop.
- **Call only for judgment.** A call has something to try and one question about it. Being
  done is not a reason to interrupt someone. What the person says goes back to the agent
  in a form it can act on, and silence is never taken for a yes.
- **Keep the work running.** Leaving a view should leave the build, the
  conversation and the application running. If the target has changed,
  say so before showing a different result.
- **Let people and tools inspect the same work.** A developer using the
  app and an agent using the CLI should be able to identify the same run
  and tell what evidence is missing. Asking an agent to investigate a
  failure should work even when the developer has no viewer open.
- **Leave the decision with the developer.** Finding a window can take
  just an identifier. Investigating a visual glitch may take a few frames.
  Let the developer choose what to share, for how long, and whether anyone
  else may act on it.

For each proposal, ask what the developer will be able to try when they
come back, and which decision that will help them make.

See the [README](../README.md) for what works today and
[applications across platforms](platforms.md) for how the design supports
those choices.
