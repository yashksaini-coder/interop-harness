# `:` command palette, in the real binary

`tui-drive.py` against the ut-fault test repo (Docker stopped, release build):

```
python3 measurements/remake/tui-drive.py OUT '[[":",1,"open"],["matrix row",1,"typed"],["\r",2,"done"],["q",1,"quit"]]' \
  ./target/release/peermatrix tui --repo /tmp/pm/ut-fault
```

- `02-typed.txt`: `:` then `matrix row` leaves one match, "Matrix: run this row", key `r`.
- `03-done.txt`: Enter went to the Matrix and pressed `r`; with no Docker and nothing picked on
  that row it says "No tests there for this transport", the same as pressing `r` there.
