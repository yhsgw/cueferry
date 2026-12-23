# Records docs/img/demo.gif against the demo daemon (made-up data). Run it with scripts/record-demo.sh.
Output docs/img/demo.gif

# More than 100 columns: enough for the queue beside the list.
Set Shell bash
Set FontSize 15
Set LetterSpacing 0
Set Width 1000
Set Height 460
Set Padding 12
Set Framerate 10
Set TypingSpeed 70ms

Hide
Type "clear && cueferry tui"
Enter
Sleep 2s
Show

# Home, then Liked Songs with the queue beside the list.
Sleep 1.5s
Type "4"
Sleep 800ms
Type "S"
Sleep 1500ms
Type "W"
Sleep 1500ms

# Add a track to the queue, then play on from another one.
Type@250ms "jjj"
Sleep 500ms
Type "a"
Sleep 2s
Type@250ms "jj"
Sleep 500ms
Enter
Sleep 2500ms

# Search.
Type "/"
Sleep 400ms
Type "demo tune"
Sleep 1500ms
Enter
Sleep 2s

# The mini view.
Type "M"
Sleep 3s
