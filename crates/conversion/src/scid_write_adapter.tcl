# Independently authored adapter to the installed Scid Tcl API.
# No Scid code is copied or linked. Arguments are data, never evaluated.
if {[llength $argv] != 3} { exit 2 }
lassign $argv src dst expected
if {[catch {sc_base create SCID4 $dst} result]} { puts stderr $result; exit 1 }
set db [sc_base current]
if {[catch {sc_base import $db $src} result]} {
    puts stderr $result
    catch {sc_base close $db}
    exit 1
}
set count [lindex $result 0]
set warning [lindex $result 1]
if {$warning ne "" || ![string is integer -strict $count] || $count != $expected} {
    puts stderr "Import warnings or unexpected game count"
    catch {sc_base close $db}
    exit 1
}
if {[catch {sc_base close $db} result]} { puts stderr $result; exit 1 }
exit 0
