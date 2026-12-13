# A terminal with no optional keyboard protocol: typing a prompt, fixing
# it with word motions and kills, and pasting into it.
input "fix teh build"
  f
  i
  x
  Space
  t
  e
  h
  Space
  b
  u
  i
  l
  d
input "\eb\eb\x04\x04\x04"
  Alt+b
  Alt+b
  Ctrl+d
  Ctrl+d
  Ctrl+d
input "the"
  t
  h
  e
input "\e[1;5D\e[1;5C\e[H\e[F\eOH\eOF\e[1~\e[4~"
  Ctrl+Left
  Ctrl+Right
  Home
  End
  Home
  End
  Home
  End
input "\e[A\e[B\eOC\eOD\e[1;2A\e[1;3B\e[3~\e[2~\e[5~\e[6~\e[Z"
  Up
  Down
  Right
  Left
  Shift+Up
  Alt+Down
  Delete
  Insert
  PageUp
  PageDown
  Shift+Tab
input "\x0b\x15\x17\x19\ey\x1f\x7f\e\x7f\x08\x0a\\\r"
  Ctrl+k
  Ctrl+u
  Ctrl+w
  Ctrl+y
  Alt+y
  Ctrl+_
  Backspace
  Alt+Backspace
  Ctrl+h
  Ctrl+j
  \
  Enter
input "\eOP\eOQ\eOR\eOS\e[15~\e[24~\e[15;5~"
  F1
  F2
  F3
  F4
  F5
  F12
  Ctrl+F5
input "日本語 é 🙂"
  日
  本
  語
  Space
  é
  Space
  🙂
input "\e[200~y\rnext line\r\e]52;c;aGk=\a\x1b[31mred\e[0m\tend\e[201~"
  paste "y\nnext line\nred\tend"
# A lone Esc waits for the timeout; Ctrl+c and Ctrl+d do not.
input "\e"
timeout
  Escape
input "\x03\x04\x1a"
  Ctrl+c
  Ctrl+d
  Ctrl+z
