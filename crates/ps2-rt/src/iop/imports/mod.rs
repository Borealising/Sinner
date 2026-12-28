//! HLE import modules of the IOP (one file per IOP module, 1:1 with
//! `ps2xIOP/src/emulator/imports/iop_*.cpp`).
pub mod cdvd;
pub mod heaplib;
pub mod intrman;
pub mod ioman;
pub mod loadcore;
pub mod registry;
pub mod stdio;
pub mod sysclib;
pub mod sysmem;
pub mod timrman;
pub mod vblank;
