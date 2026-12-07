DefinitionBlock ("", "DSDT", 2, "NXT", "FUZZ", 1)
{
    OperationRegion (ECR, EmbeddedControl, 0, 0xFF)
    Field (ECR, ByteAcc, Lock, Preserve) { BST0, 8, BRC0, 16, BFC0, 16, BV00, 16 }
    OperationRegion (GNV, SystemMemory, 0x7F000000, 0x100)
    Field (GNV, AnyAcc, NoLock, Preserve) { OSYS, 16, PWRS, 8, Offset (0x10), BUF0, 64 }
    Name (PKG0, Package () { 1, 0x1234, "abc", Buffer (4) { 1, 2, 3, 4 }, Package () { 5, 6 } })
    Mutex (MUT0, 0)
    Device (BAT0) {
        Name (_HID, EisaId ("PNP0C0A"))
        Name (_UID, 1)
        Name (BIFP, Package (13) { 0, 5000, 4800, 1, 7600, 500, 200, 10, 10, "Model", "1", "LION", "Vendor" })
        Name (BSTP, Package (4) { 0, 0, 0, 0 })
        Method (_STA, 0, NotSerialized) { If (LEqual (BST0, 0xFF)) { Return (0x0F) } Return (0x1F) }
        Method (_BIF, 0, Serialized) {
            Acquire (MUT0, 0xFFFF)
            Store (BFC0, Index (BIFP, 2))
            Release (MUT0)
            Return (BIFP)
        }
        Method (_BST, 0, Serialized) {
            Local0 = 0
            Local1 = 0
            While (Local1 < 10) { Local0 += Local1 * 3; Local1++ }
            BSTP[0] = BST0 & 0x07
            BSTP[1] = Local0
            BSTP[2] = BRC0
            BSTP[3] = BV00
            Local2 = ToBuffer (DerefOf (PKG0[2]))
            Local3 = SizeOf (Local2)
            CreateDWordField (BUF0, 0, DW00)
            Return (BSTP)
        }
    }
    Device (ADP1) {
        Name (_HID, "ACPI0003")
        Method (_PSR, 0, NotSerialized) { Return (PWRS) }
    }
    Method (MOSI, 1) { If (_OSI ("Windows 2015")) { Return (Ones) } Return (Zero) }
    Scope (\_SB) {
        Method (TST1, 2) { If (Arg0 > Arg1) { Return (ShiftLeft (Arg0, 2)) } Else { Return (Concatenate ("x", "y")) } }
    }
}
