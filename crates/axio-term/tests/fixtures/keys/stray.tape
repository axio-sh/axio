# Reports and replies the host never asked for, mixed with typing. Only
# the typed keys come out; nothing else becomes a key press.
input "a\e[<0;10;5Mb\e[<0;10;5mc"
  a
  b
  c
input "\e]11;rgb:1e1e/1e1e/1e1e\ad\e]10;rgb:ffff/ffff/ffff\e\\e"
  d
  e
input "\eP>|xterm(388)\e\\f\e_Gi=1;OK\e\\g\e^pm\e\\h\eXsos\e\\i"
  f
  g
  h
  i
input "\e[I\e[Oj\e[2;5R\e[?1;2c\e[?2026;2$y"
  j
  attributes
  mode 2026 2
input "\e[48;24;80;480;800t\e[999Xk\e[201~l"
  resize 80x24
  k
  l
input "\x80\xff\xc3m\xe6\xbcn"
  m
  n
# A sequence interrupted by a control keeps only the control.
input "\e[1;\x03\e[\e[B"
  Ctrl+c
  Down
