# Records docs/img/demo.gif against the demo daemon (made-up data). Run it with scripts/record-demo.sh.
Output docs/img/demo.gif

Set Shell bash
Set FontSize 16
Set Width 900
Set Height 460
Set Padding 12
Set Framerate 10
Set TypingSpeed 70ms

Hide
Type "clear && cueferry tui"
Enter
Sleep 2s
Show

# Home, then the queue.
Sleep 1.5s
Type "3"
Sleep 2s

# Search, then add a track to the queue.
Type "2"
Sleep 600ms
Type "/"
Type "demo tune"
Sleep 1500ms
Enter
Sleep 1500ms
Type "a"
Sleep 2s

# Turn shuffle on (this refreshes the queue), then look at the queue and the devices.
Type "s"
Sleep 800ms
Type "3"
Sleep 3s
Type "5"
Sleep 2500ms
