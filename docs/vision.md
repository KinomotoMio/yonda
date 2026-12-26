# Yonda's vision

**You and your agent should be able to say “here” as easily as two people
sitting at the same screen.**

An agent calls you over to a tea shop it built. “Which photo should go first?”
You point at one. “This one. Keep the crop.” The agent gets the picture,
the element and your words, in the conversation that needed them.

Now imagine arranging a song. You stop playback, draw a box around two beats
and send the window picture. The agent points a beat earlier on that very
frame. “What if the drums come in here?” You can still see what it means
after moving the playhead or closing the project.

The name Yonda plays on two Japanese expressions. *Yonda?* can mean
“Did you call me?” and *yonda* can mean “I read it.” In this story, both
lines belong to you. You step away as the author of a request. When the
work needs your judgment, you come back as the first reader of the result.
Trying what the agent built tells you what to write next.

You should not have to keep checking whether it is time to come back.
**The agent calls, and answering the call puts you in front of what it is about.**

## The moment that matters

Pointing takes a second. Finding the right window again, describing a spot
in words and matching the answer to the right conversation can take much
longer. Yonda should do that work for both sides.

**Asking about a place should cost the agent about as much as sending a
message.** Give it the page and a selector, or a picture the person shared
and a position. Yonda brings the two together. The agent decides what to
ask, what the answer changes and whether another question would help.

## How we choose what to build

- **Keep “here” unambiguous.** A live page should follow the element as it
  moves. A comment about a particular moment should stay with the exact
  frame. Let either person point, correct the other or just use words.
- **Go straight to the result.** Start with the developer's existing SSH
  setup. For a web app, bring the live page into a local browser. For a
  native app, bring the relevant window. A server can have something worth
  trying even when it has no desktop.
- **Call when the person is needed.** A call is made because an agent cannot settle
  something without them, whether or not there is anything to look at. A page, a choice or
  a place in the page is something it may bring along. One thing is asked at a time. What the
  person says goes back to the agent in a form it can act on, “not now” is an answer they can
  give, and silence is never taken for a yes. By default an agent gets a reminder to call
  while the person is connected remotely, even while a window is streaming. They can also
  choose reminders on a single Mac or turn them off. Alerts follow the device in use.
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

For each proposal, ask what the agent needs of the developer, what they
have before them when they come back, and which decision that will help them make.

See the [README](../README.md) for what works today and
[applications across platforms](platforms.md) for how the design supports
those choices.
