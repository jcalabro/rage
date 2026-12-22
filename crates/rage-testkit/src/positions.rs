//! Positions with published move counts.
//!
//! The first six are the standard set from the Chess Programming Wiki. The others were collected
//! from two independent MIT-licensed test suites and target one special rule each.

/// A position and its number of legal move sequences from depth 1 upwards.
#[derive(Debug, Clone, Copy)]
pub struct Counts {
    pub name: &'static str,
    pub fen: &'static str,
    pub nodes: &'static [u64],
}

pub const COUNTS: [Counts; 25] = [
    Counts {
        name: "the starting position",
        fen: "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        nodes: &[20, 400, 8902, 197_281, 4_865_609, 119_060_324],
    },
    Counts {
        name: "many captures and castling",
        fen: "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        nodes: &[48, 2039, 97_862, 4_085_603, 193_690_690],
    },
    Counts {
        name: "rook endgame with en passant pins",
        fen: "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        nodes: &[14, 191, 2812, 43_238, 674_624, 11_030_083, 178_633_661],
    },
    Counts {
        name: "promotions with check",
        fen: "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        nodes: &[6, 264, 9467, 422_333, 15_833_292],
    },
    Counts {
        name: "promotion by capture",
        fen: "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
        nodes: &[44, 1486, 62_379, 2_103_487, 89_941_194],
    },
    Counts {
        name: "quiet middlegame",
        fen: "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
        nodes: &[46, 2079, 89_890, 3_894_594, 164_075_551],
    },
    Counts {
        name: "en passant gives check",
        fen: "8/5k2/8/2Pp4/2B5/1K6/8/8 w - d6 0 1",
        nodes: &[15, 126, 1928, 13_931, 206_379, 1_440_467],
    },
    Counts {
        name: "en passant pinned along the rank",
        fen: "8/8/8/8/k2Pp2Q/8/8/3K4 b - d3 0 1",
        nodes: &[6, 136, 863, 20_471, 117_741, 2_822_114],
    },
    Counts {
        name: "rights lost by rook capture",
        fen: "r3k2r/1b4bq/8/8/8/8/7B/R3K2R w KQkq - 0 1",
        nodes: &[26, 1141, 27_826, 1_274_206],
    },
    Counts {
        name: "castling through attack",
        fen: "r3k2r/8/3Q4/8/8/5q2/8/R3K2R b KQkq - 0 1",
        nodes: &[44, 1494, 50_509, 1_720_476],
    },
    Counts {
        name: "promotion captures a castling rook",
        fen: "r3k2r/1P4P1/8/8/8/8/1p4p1/R3K2R w KQkq - 0 1",
        nodes: &[39, 1007, 28_659, 764_007],
    },
    Counts {
        name: "promotions",
        fen: "n1n5/PPPk4/8/8/8/8/4Kppp/5N1N b - - 0 1",
        nodes: &[24, 496, 9483, 182_838, 3_605_103],
    },
    Counts {
        name: "promoting out of check",
        fen: "2K2r2/4P3/8/8/8/8/8/3k4 w - - 0 1",
        nodes: &[11, 133, 1442, 19_174, 266_199, 3_821_001],
    },
    Counts {
        name: "double check",
        fen: "8/8/2k5/5q2/5n2/8/5K2/8 b - - 0 1",
        nodes: &[37, 183, 6559, 23_527],
    },
    Counts {
        name: "218 moves",
        fen: "R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1",
        nodes: &[218, 99, 19_073, 85_043],
    },
    Counts {
        name: "960: castling rook is pinned by a rook",
        fen: "4k3/8/8/8/8/8/8/rR2K1N1 w B - 0 1",
        nodes: &[11, 136, 2219, 34_391, 639_721],
    },
    Counts {
        name: "960: castling rook is pinned by a queen",
        fen: "4k3/8/8/8/8/8/8/qR2K1R1 w GB - 0 1",
        nodes: &[18, 321, 6513, 138_331, 2_929_982],
    },
    Counts {
        name: "960: castling that cutechess refused",
        fen: "r1k1N2R/pp1pbr2/3p4/P7/8/2P2n2/1PBP4/RK6 b a - 4 28",
        nodes: &[27, 820, 20_074, 612_061],
    },
    Counts {
        name: "960: checkmate that cutechess missed",
        fen: "rk2Q3/1p4p1/1B6/4p3/p5p1/2Kp2P1/PP4P1/R7 b a - 0 34",
        nodes: &[0],
    },
    Counts {
        name: "960: king does not move when castling",
        fen: "5k2/8/8/8/8/8/8/R5KR w HA - 0 1",
        nodes: &[25, 111, 3049, 14_860, 428_316],
    },
    Counts {
        name: "960: promotions and castling",
        fen: "1rk1r3/P1P2P2/8/8/8/8/p1p2p2/1RK1R3 w EBeb - 0 1",
        nodes: &[42, 1195, 34_344, 907_482],
    },
    Counts {
        name: "960: right belongs to the inner rook",
        fen: "rn2k1r1/ppp1pp1p/3p2p1/5bn1/P7/2N2B2/1PPPPP2/2BNK1RR w Gga - 4 11",
        nodes: &[33, 1072, 35_141, 1_111_449],
    },
    Counts {
        name: "960: different starts, first",
        fen: "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RKRNNQBB w CAha - 0 1",
        nodes: &[20, 400, 9014, 199_826, 4_972_550],
    },
    Counts {
        name: "960: different starts, second",
        fen: "bqnrknbr/pppppppp/8/8/8/8/PPPPPPPP/RKNRBBNQ w DAhd - 0 1",
        nodes: &[20, 400, 8958, 201_623, 4_946_404],
    },
    Counts {
        name: "en passant uncovers a diagonal",
        fen: "8/5bk1/8/2Pp4/8/1K6/8/8 w - d6 0 1",
        nodes: &[8, 104, 736, 9287, 62_297, 824_064],
    },
];

/// An impossible position with 263 moves. It must be refused.
pub const TOO_MANY_QUEENS: &str = "QQQQQQQQ/Q6Q/Q6Q/Q6Q/Q6Q/QQ5Q/ppQ4Q/kNQQQQQK w - - 0 1";
