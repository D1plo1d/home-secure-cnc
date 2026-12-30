// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2023  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2018-2023  Eric Callahan, Stephan Oelze and others (klippy/extras/tmc*.py)
//
// Made by tools/klipper/drivers.py from Klipper (https://www.klipper3d.org).

use crate::tmc::{Table, Wire};

/// By `hs_cnc::Chip`.
pub const TABLES: [Table; 7] = [
    Table {
        wire: Wire::Spi,
        hertz: 13200000.0,
        most: 2.0,
        registers: &[
            0x00, // GCONF
            0x10, // IHOLD_IRUN
            0x11, // TPOWERDOWN
            0x13, // TPWMTHRS
            0x14, // TCOOLTHRS
            0x15, // THIGH
            0x60, // MSLUT0
            0x61, // MSLUT1
            0x62, // MSLUT2
            0x63, // MSLUT3
            0x64, // MSLUT4
            0x65, // MSLUT5
            0x66, // MSLUT6
            0x67, // MSLUT7
            0x68, // MSLUTSEL
            0x69, // MSLUTSTART
            0x6c, // CHOPCONF
            0x6d, // COOLCONF
            0x70, // PWMCONF
        ],
        fields: &[
            ("en_pwm_mode", 0, 0x4, false),
            ("diag0_stall", 0, 0x80, false),
            ("diag1_stall", 0, 0x100, false),
            ("ihold", 1, 0x1f, false),
            ("irun", 1, 0x1f00, false),
            ("iholddelay", 1, 0xf0000, false),
            ("tpowerdown", 2, 0xff, false),
            ("tpwmthrs", 3, 0xfffff, false),
            ("tcoolthrs", 4, 0xfffff, false),
            ("thigh", 5, 0xfffff, false),
            ("mslut0", 6, 0xffffffff, false),
            ("mslut1", 7, 0xffffffff, false),
            ("mslut2", 8, 0xffffffff, false),
            ("mslut3", 9, 0xffffffff, false),
            ("mslut4", 10, 0xffffffff, false),
            ("mslut5", 11, 0xffffffff, false),
            ("mslut6", 12, 0xffffffff, false),
            ("mslut7", 13, 0xffffffff, false),
            ("x3", 14, 0xff000000, false),
            ("x2", 14, 0xff0000, false),
            ("x1", 14, 0xff00, false),
            ("w3", 14, 0xc0, false),
            ("w2", 14, 0x30, false),
            ("w1", 14, 0xc, false),
            ("w0", 14, 0x3, false),
            ("start_sin", 15, 0xff, false),
            ("start_sin90", 15, 0xff0000, false),
            ("toff", 16, 0xf, false),
            ("hstrt", 16, 0x70, false),
            ("hend", 16, 0x780, false),
            ("tbl", 16, 0x18000, false),
            ("vsense", 16, 0x20000, false),
            ("vhighfs", 16, 0x40000, false),
            ("vhighchm", 16, 0x80000, false),
            ("mres", 16, 0xf000000, false),
            ("intpol", 16, 0x10000000, false),
            ("semin", 17, 0xf, false),
            ("seup", 17, 0x60, false),
            ("semax", 17, 0xf00, false),
            ("sedn", 17, 0x6000, false),
            ("seimin", 17, 0x8000, false),
            ("sgt", 17, 0x7f0000, true),
            ("sfilt", 17, 0x1000000, false),
            ("pwm_ampl", 18, 0xff, false),
            ("pwm_grad", 18, 0xff00, false),
            ("pwm_freq", 18, 0x30000, false),
            ("pwm_autoscale", 18, 0x40000, false),
            ("freewheel", 18, 0x300000, false),
        ],
        usual: &[
            ("mslut0", 0xaaaab554),
            ("mslut1", 0x4a9554aa),
            ("mslut2", 0x24492929),
            ("mslut3", 0x10104222),
            ("mslut4", 0xfbffffff),
            ("mslut5", 0xb5bb777d),
            ("mslut6", 0x49295556),
            ("mslut7", 0x404222),
            ("w0", 0x2),
            ("w1", 0x1),
            ("w2", 0x1),
            ("w3", 0x1),
            ("x1", 0x80),
            ("x2", 0xff),
            ("x3", 0xff),
            ("start_sin", 0x0),
            ("start_sin90", 0xf7),
            ("toff", 0x4),
            ("hstrt", 0x0),
            ("hend", 0x7),
            ("tbl", 0x1),
            ("vhighfs", 0x0),
            ("vhighchm", 0x0),
            ("semin", 0x0),
            ("seup", 0x0),
            ("semax", 0x0),
            ("sedn", 0x0),
            ("seimin", 0x0),
            ("sgt", 0x0),
            ("sfilt", 0x0),
            ("iholddelay", 0x8),
            ("pwm_ampl", 0x80),
            ("pwm_grad", 0x4),
            ("pwm_freq", 0x1),
            ("pwm_autoscale", 0x1),
            ("freewheel", 0x0),
            ("tpowerdown", 0x0),
        ],
    },
    Table {
        wire: Wire::Uart(0),
        hertz: 12000000.0,
        most: 2.0,
        registers: &[
            0x00, // GCONF
            0x03, // SLAVECONF
            0x10, // IHOLD_IRUN
            0x11, // TPOWERDOWN
            0x13, // TPWMTHRS
            0x6c, // CHOPCONF
            0x70, // PWMCONF
        ],
        fields: &[
            ("en_spreadcycle", 0, 0x4, false),
            ("pdn_disable", 0, 0x40, false),
            ("mstep_reg_select", 0, 0x80, false),
            ("multistep_filt", 0, 0x100, false),
            ("senddelay", 1, 0xf00, false),
            ("ihold", 2, 0x1f, false),
            ("irun", 2, 0x1f00, false),
            ("iholddelay", 2, 0xf0000, false),
            ("tpowerdown", 3, 0xff, false),
            ("tpwmthrs", 4, 0xfffff, false),
            ("toff", 5, 0xf, false),
            ("hstrt", 5, 0x70, false),
            ("hend", 5, 0x780, false),
            ("tbl", 5, 0x18000, false),
            ("vsense", 5, 0x20000, false),
            ("mres", 5, 0xf000000, false),
            ("intpol", 5, 0x10000000, false),
            ("pwm_ofs", 6, 0xff, false),
            ("pwm_grad", 6, 0xff00, false),
            ("pwm_freq", 6, 0x30000, false),
            ("pwm_autoscale", 6, 0x40000, false),
            ("pwm_autograd", 6, 0x80000, false),
            ("freewheel", 6, 0x300000, false),
            ("pwm_reg", 6, 0xf000000, false),
            ("pwm_lim", 6, 0xf0000000, false),
        ],
        usual: &[
            ("multistep_filt", 0x1),
            ("toff", 0x3),
            ("hstrt", 0x5),
            ("hend", 0x0),
            ("tbl", 0x2),
            ("iholddelay", 0x8),
            ("pwm_ofs", 0x24),
            ("pwm_grad", 0xe),
            ("pwm_freq", 0x1),
            ("pwm_autoscale", 0x1),
            ("pwm_autograd", 0x1),
            ("freewheel", 0x0),
            ("pwm_reg", 0x8),
            ("pwm_lim", 0xc),
            ("tpowerdown", 0x14),
        ],
    },
    Table {
        wire: Wire::Uart(3),
        hertz: 12000000.0,
        most: 2.0,
        registers: &[
            0x00, // GCONF
            0x03, // SLAVECONF
            0x10, // IHOLD_IRUN
            0x11, // TPOWERDOWN
            0x13, // TPWMTHRS
            0x6c, // CHOPCONF
            0x70, // PWMCONF
            0x42, // COOLCONF
            0x40, // SGTHRS
            0x14, // TCOOLTHRS
        ],
        fields: &[
            ("en_spreadcycle", 0, 0x4, false),
            ("pdn_disable", 0, 0x40, false),
            ("mstep_reg_select", 0, 0x80, false),
            ("multistep_filt", 0, 0x100, false),
            ("senddelay", 1, 0xf00, false),
            ("ihold", 2, 0x1f, false),
            ("irun", 2, 0x1f00, false),
            ("iholddelay", 2, 0xf0000, false),
            ("tpowerdown", 3, 0xff, false),
            ("tpwmthrs", 4, 0xfffff, false),
            ("toff", 5, 0xf, false),
            ("hstrt", 5, 0x70, false),
            ("hend", 5, 0x780, false),
            ("tbl", 5, 0x18000, false),
            ("vsense", 5, 0x20000, false),
            ("mres", 5, 0xf000000, false),
            ("intpol", 5, 0x10000000, false),
            ("pwm_ofs", 6, 0xff, false),
            ("pwm_grad", 6, 0xff00, false),
            ("pwm_freq", 6, 0x30000, false),
            ("pwm_autoscale", 6, 0x40000, false),
            ("pwm_autograd", 6, 0x80000, false),
            ("freewheel", 6, 0x300000, false),
            ("pwm_reg", 6, 0xf000000, false),
            ("pwm_lim", 6, 0xf0000000, false),
            ("semin", 7, 0xf, false),
            ("seup", 7, 0x60, false),
            ("semax", 7, 0xf00, false),
            ("sedn", 7, 0x6000, false),
            ("seimin", 7, 0x8000, false),
            ("sgthrs", 8, 0xff, false),
            ("tcoolthrs", 9, 0xfffff, false),
        ],
        usual: &[
            ("multistep_filt", 0x1),
            ("toff", 0x3),
            ("hstrt", 0x5),
            ("hend", 0x0),
            ("tbl", 0x2),
            ("semin", 0x0),
            ("seup", 0x0),
            ("semax", 0x0),
            ("sedn", 0x0),
            ("seimin", 0x0),
            ("iholddelay", 0x8),
            ("pwm_ofs", 0x24),
            ("pwm_grad", 0xe),
            ("pwm_freq", 0x1),
            ("pwm_autoscale", 0x1),
            ("pwm_autograd", 0x1),
            ("freewheel", 0x0),
            ("pwm_reg", 0x8),
            ("pwm_lim", 0xc),
            ("tpowerdown", 0x14),
            ("sgthrs", 0x0),
        ],
    },
    Table {
        wire: Wire::Either(7),
        hertz: 12500000.0,
        most: 0.0,
        registers: &[
            0x6d, // COOLCONF
            0x6c, // CHOPCONF
            0x00, // GCONF
            0x0b, // GLOBALSCALER
            0x10, // IHOLD_IRUN
            0x60, // MSLUT0
            0x61, // MSLUT1
            0x62, // MSLUT2
            0x63, // MSLUT3
            0x64, // MSLUT4
            0x65, // MSLUT5
            0x66, // MSLUT6
            0x67, // MSLUT7
            0x68, // MSLUTSEL
            0x69, // MSLUTSTART
            0x70, // PWMCONF
            0x11, // TPOWERDOWN
            0x13, // TPWMTHRS
            0x14, // TCOOLTHRS
            0x15, // THIGH
            0x0a, // DRV_CONF
            0x74, // SG4_THRS
        ],
        fields: &[
            ("semin", 0, 0xf, false),
            ("seup", 0, 0x60, false),
            ("semax", 0, 0xf00, false),
            ("sedn", 0, 0x6000, false),
            ("seimin", 0, 0x8000, false),
            ("sgt", 0, 0x7f0000, true),
            ("sfilt", 0, 0x1000000, false),
            ("toff", 1, 0xf, false),
            ("hstrt", 1, 0x70, false),
            ("hend", 1, 0x780, false),
            ("fd3", 1, 0x800, false),
            ("disfdcc", 1, 0x1000, false),
            ("chm", 1, 0x4000, false),
            ("tbl", 1, 0x18000, false),
            ("vhighfs", 1, 0x40000, false),
            ("vhighchm", 1, 0x80000, false),
            ("tpfd", 1, 0xf00000, false),
            ("mres", 1, 0xf000000, false),
            ("intpol", 1, 0x10000000, false),
            ("diss2g", 1, 0x40000000, false),
            ("diss2vs", 1, 0x80000000, false),
            ("en_pwm_mode", 2, 0x4, false),
            ("multistep_filt", 2, 0x8, false),
            ("diag0_stall", 2, 0x80, false),
            ("diag1_stall", 2, 0x100, false),
            ("globalscaler", 3, 0xff, false),
            ("ihold", 4, 0x1f, false),
            ("irun", 4, 0x1f00, false),
            ("iholddelay", 4, 0xf0000, false),
            ("irundelay", 4, 0xf000000, false),
            ("mslut0", 5, 0xffffffff, false),
            ("mslut1", 6, 0xffffffff, false),
            ("mslut2", 7, 0xffffffff, false),
            ("mslut3", 8, 0xffffffff, false),
            ("mslut4", 9, 0xffffffff, false),
            ("mslut5", 10, 0xffffffff, false),
            ("mslut6", 11, 0xffffffff, false),
            ("mslut7", 12, 0xffffffff, false),
            ("x3", 13, 0xff000000, false),
            ("x2", 13, 0xff0000, false),
            ("x1", 13, 0xff00, false),
            ("w3", 13, 0xc0, false),
            ("w2", 13, 0x30, false),
            ("w1", 13, 0xc, false),
            ("w0", 13, 0x3, false),
            ("start_sin", 14, 0xff, false),
            ("start_sin90", 14, 0xff0000, false),
            ("offset_sin90", 14, 0xff000000, true),
            ("pwm_ofs", 15, 0xff, false),
            ("pwm_grad", 15, 0xff00, false),
            ("pwm_freq", 15, 0x30000, false),
            ("pwm_autoscale", 15, 0x40000, false),
            ("pwm_autograd", 15, 0x80000, false),
            ("freewheel", 15, 0x300000, false),
            ("pwm_reg", 15, 0xf000000, false),
            ("pwm_lim", 15, 0xf0000000, false),
            ("tpowerdown", 16, 0xff, false),
            ("tpwmthrs", 17, 0xfffff, false),
            ("tcoolthrs", 18, 0xfffff, false),
            ("thigh", 19, 0xfffff, false),
            ("current_range", 20, 0x3, false),
            ("slope_control", 20, 0x30, false),
            ("sg4_thrs", 21, 0xff, false),
            ("sg4_angle_offset", 21, 0x200, false),
        ],
        usual: &[
            ("mslut0", 0xaaaab554),
            ("mslut1", 0x4a9554aa),
            ("mslut2", 0x24492929),
            ("mslut3", 0x10104222),
            ("mslut4", 0xfbffffff),
            ("mslut5", 0xb5bb777d),
            ("mslut6", 0x49295556),
            ("mslut7", 0x404222),
            ("w0", 0x2),
            ("w1", 0x1),
            ("w2", 0x1),
            ("w3", 0x1),
            ("x1", 0x80),
            ("x2", 0xff),
            ("x3", 0xff),
            ("start_sin", 0x0),
            ("start_sin90", 0xf7),
            ("offset_sin90", 0x0),
            ("multistep_filt", 0x1),
            ("toff", 0x3),
            ("hstrt", 0x5),
            ("hend", 0x2),
            ("fd3", 0x0),
            ("disfdcc", 0x0),
            ("chm", 0x0),
            ("tbl", 0x2),
            ("vhighfs", 0x0),
            ("vhighchm", 0x0),
            ("tpfd", 0x4),
            ("diss2g", 0x0),
            ("diss2vs", 0x0),
            ("semin", 0x0),
            ("seup", 0x0),
            ("semax", 0x0),
            ("sedn", 0x0),
            ("seimin", 0x0),
            ("sgt", 0x0),
            ("sfilt", 0x0),
            ("iholddelay", 0x6),
            ("irundelay", 0x4),
            ("pwm_ofs", 0x1d),
            ("pwm_grad", 0x0),
            ("pwm_freq", 0x0),
            ("pwm_autoscale", 0x1),
            ("pwm_autograd", 0x1),
            ("freewheel", 0x0),
            ("pwm_reg", 0x4),
            ("pwm_lim", 0xc),
            ("tpowerdown", 0xa),
            ("sg4_thrs", 0x0),
            ("sg4_angle_offset", 0x1),
            ("slope_control", 0x0),
        ],
    },
    Table {
        wire: Wire::Spi,
        hertz: 12000000.0,
        most: 10.0,
        registers: &[
            0x6d, // COOLCONF
            0x6c, // CHOPCONF
            0x0a, // DRV_CONF
            0x00, // GCONF
            0x0b, // GLOBALSCALER
            0x10, // IHOLD_IRUN
            0x60, // MSLUT0
            0x61, // MSLUT1
            0x62, // MSLUT2
            0x63, // MSLUT3
            0x64, // MSLUT4
            0x65, // MSLUT5
            0x66, // MSLUT6
            0x67, // MSLUT7
            0x68, // MSLUTSEL
            0x69, // MSLUTSTART
            0x70, // PWMCONF
            0x11, // TPOWERDOWN
            0x13, // TPWMTHRS
            0x14, // TCOOLTHRS
            0x15, // THIGH
        ],
        fields: &[
            ("semin", 0, 0xf, false),
            ("seup", 0, 0x60, false),
            ("semax", 0, 0xf00, false),
            ("sedn", 0, 0x6000, false),
            ("seimin", 0, 0x8000, false),
            ("sgt", 0, 0x7f0000, true),
            ("sfilt", 0, 0x1000000, false),
            ("toff", 1, 0xf, false),
            ("hstrt", 1, 0x70, false),
            ("hend", 1, 0x780, false),
            ("fd3", 1, 0x800, false),
            ("disfdcc", 1, 0x1000, false),
            ("chm", 1, 0x4000, false),
            ("tbl", 1, 0x18000, false),
            ("vhighfs", 1, 0x40000, false),
            ("vhighchm", 1, 0x80000, false),
            ("tpfd", 1, 0xf00000, false),
            ("mres", 1, 0xf000000, false),
            ("intpol", 1, 0x10000000, false),
            ("diss2g", 1, 0x40000000, false),
            ("diss2vs", 1, 0x80000000, false),
            ("bbmtime", 2, 0x1f, false),
            ("bbmclks", 2, 0xf00, false),
            ("drvstrength", 2, 0xc0000, false),
            ("filt_isense", 2, 0x300000, false),
            ("en_pwm_mode", 3, 0x4, false),
            ("multistep_filt", 3, 0x8, false),
            ("diag0_stall", 3, 0x80, false),
            ("diag1_stall", 3, 0x100, false),
            ("globalscaler", 4, 0xff, false),
            ("ihold", 5, 0x1f, false),
            ("irun", 5, 0x1f00, false),
            ("iholddelay", 5, 0xf0000, false),
            ("mslut0", 6, 0xffffffff, false),
            ("mslut1", 7, 0xffffffff, false),
            ("mslut2", 8, 0xffffffff, false),
            ("mslut3", 9, 0xffffffff, false),
            ("mslut4", 10, 0xffffffff, false),
            ("mslut5", 11, 0xffffffff, false),
            ("mslut6", 12, 0xffffffff, false),
            ("mslut7", 13, 0xffffffff, false),
            ("x3", 14, 0xff000000, false),
            ("x2", 14, 0xff0000, false),
            ("x1", 14, 0xff00, false),
            ("w3", 14, 0xc0, false),
            ("w2", 14, 0x30, false),
            ("w1", 14, 0xc, false),
            ("w0", 14, 0x3, false),
            ("start_sin", 15, 0xff, false),
            ("start_sin90", 15, 0xff0000, false),
            ("pwm_ofs", 16, 0xff, false),
            ("pwm_grad", 16, 0xff00, false),
            ("pwm_freq", 16, 0x30000, false),
            ("pwm_autoscale", 16, 0x40000, false),
            ("pwm_autograd", 16, 0x80000, false),
            ("freewheel", 16, 0x300000, false),
            ("pwm_reg", 16, 0xf000000, false),
            ("pwm_lim", 16, 0xf0000000, false),
            ("tpowerdown", 17, 0xff, false),
            ("tpwmthrs", 18, 0xfffff, false),
            ("tcoolthrs", 19, 0xfffff, false),
            ("thigh", 20, 0xfffff, false),
        ],
        usual: &[
            ("mslut0", 0xaaaab554),
            ("mslut1", 0x4a9554aa),
            ("mslut2", 0x24492929),
            ("mslut3", 0x10104222),
            ("mslut4", 0xfbffffff),
            ("mslut5", 0xb5bb777d),
            ("mslut6", 0x49295556),
            ("mslut7", 0x404222),
            ("w0", 0x2),
            ("w1", 0x1),
            ("w2", 0x1),
            ("w3", 0x1),
            ("x1", 0x80),
            ("x2", 0xff),
            ("x3", 0xff),
            ("start_sin", 0x0),
            ("start_sin90", 0xf7),
            ("multistep_filt", 0x1),
            ("toff", 0x3),
            ("hstrt", 0x5),
            ("hend", 0x2),
            ("fd3", 0x0),
            ("disfdcc", 0x0),
            ("chm", 0x0),
            ("tbl", 0x2),
            ("vhighfs", 0x0),
            ("vhighchm", 0x0),
            ("tpfd", 0x4),
            ("diss2g", 0x0),
            ("diss2vs", 0x0),
            ("semin", 0x0),
            ("seup", 0x0),
            ("semax", 0x0),
            ("sedn", 0x0),
            ("seimin", 0x0),
            ("sgt", 0x0),
            ("sfilt", 0x0),
            ("drvstrength", 0x0),
            ("bbmclks", 0x4),
            ("bbmtime", 0x0),
            ("filt_isense", 0x0),
            ("iholddelay", 0x6),
            ("pwm_ofs", 0x1e),
            ("pwm_grad", 0x0),
            ("pwm_freq", 0x0),
            ("pwm_autoscale", 0x1),
            ("pwm_autograd", 0x1),
            ("freewheel", 0x0),
            ("pwm_reg", 0x4),
            ("pwm_lim", 0xc),
            ("tpowerdown", 0xa),
        ],
    },
    Table {
        wire: Wire::Short,
        hertz: 0.0,
        most: 2.4,
        registers: &[
            0x00, // DRVCTRL
            0x08, // CHOPCONF
            0x0a, // SMARTEN
            0x0c, // SGCSCONF
            0x0e, // DRVCONF
        ],
        fields: &[
            ("mres", 0, 0xf, false),
            ("intpol", 0, 0x200, false),
            ("toff", 1, 0xf, false),
            ("hstrt", 1, 0x70, false),
            ("hend", 1, 0x780, false),
            ("hdec", 1, 0x1800, false),
            ("rndtf", 1, 0x2000, false),
            ("chm", 1, 0x4000, false),
            ("tbl", 1, 0x18000, false),
            ("semin", 2, 0xf, false),
            ("seup", 2, 0x60, false),
            ("semax", 2, 0xf00, false),
            ("sedn", 2, 0x6000, false),
            ("seimin", 2, 0x8000, false),
            ("cs", 3, 0x1f, false),
            ("sgt", 3, 0x7f00, true),
            ("sfilt", 3, 0x10000, false),
            ("vsense", 4, 0x40, false),
            ("sdoff", 4, 0x80, false),
            ("ts2g", 4, 0x300, false),
            ("diss2g", 4, 0x400, false),
            ("slpl", 4, 0x3000, false),
            ("slph", 4, 0xc000, false),
        ],
        usual: &[
            ("tbl", 0x2),
            ("rndtf", 0x0),
            ("hdec", 0x0),
            ("chm", 0x0),
            ("hend", 0x3),
            ("hstrt", 0x3),
            ("toff", 0x4),
            ("seimin", 0x0),
            ("sedn", 0x0),
            ("semax", 0x0),
            ("seup", 0x0),
            ("semin", 0x0),
            ("sfilt", 0x0),
            ("sgt", 0x0),
            ("slph", 0x0),
            ("slpl", 0x0),
            ("diss2g", 0x0),
            ("ts2g", 0x3),
        ],
    },
    Table {
        wire: Wire::Spi,
        hertz: 16000000.0,
        most: 0.0,
        registers: &[
            0x00, // GCONF
            0x02, // DO_CONF
            0x03, // DO_SCOPE_CONF
            0x0a, // DRV_CONF
            0x0b, // PLL
            0x10, // IHOLD_IRUN
            0x11, // TPOWERDOWN
            0x13, // TPWMTHRS
            0x14, // TCOOLTHRS
            0x15, // THIGH
            0x60, // MSLUT0
            0x61, // MSLUT1
            0x62, // MSLUT2
            0x63, // MSLUT3
            0x64, // MSLUT4
            0x65, // MSLUT5
            0x66, // MSLUT6
            0x67, // MSLUT7
            0x68, // MSLUTSEL
            0x69, // MSLUTSTART
            0x6c, // CHOPCONF
            0x6d, // COOLCONF
        ],
        fields: &[
            ("en_pwm_mode", 0, 0x2, false),
            ("multistep_filt", 0, 0x4, false),
            ("step_dir", 0, 0x80000000, false),
            ("do0_error", 1, 0x1, false),
            ("do0_scope_en", 2, 0x1, false),
            ("current_range", 3, 0x3, false),
            ("current_range_scale", 3, 0xc, false),
            ("slope_control", 3, 0x30, false),
            ("clk_sys_sel", 4, 0x4, false),
            ("clk_fsm_ena", 4, 0x8, false),
            ("clock_divider", 4, 0x3e0, false),
            ("ihold", 5, 0xff, false),
            ("irun", 5, 0xff00, false),
            ("iholddelay", 5, 0xff0000, false),
            ("irundelay", 5, 0xf000000, false),
            ("tpowerdown", 6, 0xff, false),
            ("tpwmthrs", 7, 0xfffff, false),
            ("tcoolthrs", 8, 0xfffff, false),
            ("thigh", 9, 0xfffff, false),
            ("mslut0", 10, 0xffffffff, false),
            ("mslut1", 11, 0xffffffff, false),
            ("mslut2", 12, 0xffffffff, false),
            ("mslut3", 13, 0xffffffff, false),
            ("mslut4", 14, 0xffffffff, false),
            ("mslut5", 15, 0xffffffff, false),
            ("mslut6", 16, 0xffffffff, false),
            ("mslut7", 17, 0xffffffff, false),
            ("x3", 18, 0xff000000, false),
            ("x2", 18, 0xff0000, false),
            ("x1", 18, 0xff00, false),
            ("w3", 18, 0xc0, false),
            ("w2", 18, 0x30, false),
            ("w1", 18, 0xc, false),
            ("w0", 18, 0x3, false),
            ("start_sin", 19, 0xff, false),
            ("start_sin90", 19, 0xff0000, false),
            ("offset_sin90", 19, 0xff000000, true),
            ("toff", 20, 0xf, false),
            ("hstrt", 20, 0x70, false),
            ("hend", 20, 0x780, false),
            ("fd3", 20, 0x800, false),
            ("disfdcc", 20, 0x1000, false),
            ("chm", 20, 0x4000, false),
            ("tbl", 20, 0x18000, false),
            ("tpfd", 20, 0xf00000, false),
            ("mres", 20, 0xf000000, false),
            ("intpol", 20, 0x10000000, false),
            ("sgt", 21, 0x7f0000, true),
        ],
        usual: &[
            ("mslut0", 0xaaaab554),
            ("mslut1", 0x4a9554aa),
            ("mslut2", 0x24492929),
            ("mslut3", 0x10104222),
            ("mslut4", 0xfbffffff),
            ("mslut5", 0xb5bb777d),
            ("mslut6", 0x49295556),
            ("mslut7", 0x404222),
            ("w0", 0x2),
            ("w1", 0x1),
            ("w2", 0x1),
            ("w3", 0x1),
            ("x1", 0x80),
            ("x2", 0xff),
            ("x3", 0xff),
            ("start_sin", 0x0),
            ("start_sin90", 0xf7),
            ("offset_sin90", 0x0),
            ("multistep_filt", 0x1),
            ("toff", 0x3),
            ("hstrt", 0x5),
            ("hend", 0x2),
            ("fd3", 0x0),
            ("disfdcc", 0x0),
            ("chm", 0x0),
            ("tbl", 0x2),
            ("tpfd", 0x4),
            ("iholddelay", 0x7),
            ("irundelay", 0x4),
            ("tpowerdown", 0xa),
            ("slope_control", 0x3),
        ],
    },
];
