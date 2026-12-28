/* How the second core starts. esp-hal gets from the first of these functions to the second with a
   jump that reaches a megabyte, and with more code than that they may lie further apart. So both
   are taken out of `.text`, and put right behind it. This has to come before `linkall.x`. */
SECTIONS {
  .text.second_core : ALIGN(4) {
    *(.text.*start_core1_init .text.*start_core1_init_impl)
    . = ALIGN(4);
  } > ROTEXT
}
INSERT AFTER .text;
