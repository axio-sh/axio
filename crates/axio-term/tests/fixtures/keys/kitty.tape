# A terminal with the kitty keyboard protocol and the disambiguate flag:
# the startup replies, then keys that legacy encodings cannot tell apart.
input "\e[?0u\e[?62;22c"
  keyboard 0
  attributes
input "one\e[13;2utwo\e[13u"
  o
  n
  e
  Shift+Enter
  t
  w
  o
  Enter
input "\e[27u\e[27u\e[13;3u\e[99;5u\e[100;5u\e[122;5u\e[106;5u"
  Escape
  Escape
  Alt+Enter
  Ctrl+c
  Ctrl+d
  Ctrl+z
  Ctrl+j
input "\e[45;6u\e[47;5u\e[127;3u\e[127;5u\e[9;2u\e[98;3u"
  Ctrl+Shift+-
  Ctrl+/
  Alt+Backspace
  Ctrl+Backspace
  Shift+Tab
  Alt+b
# Functional keys keep their legacy form, with modifiers.
input "\e[1;5D\e[3;3~\e[A"
  Ctrl+Left
  Alt+Delete
  Up
# Shifted text, keypad keys, repeats; releases and lone modifiers are not presses.
input "\e[97:65;2u\e[57399u\e[57414u\e[57417;5u\e[97;1:2u\e[97;1:3u\e[57441;2u"
  A
  0
  Enter
  Ctrl+Left
  a
