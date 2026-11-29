import mage.cards.repository.CardScanner;

/**
 * Builds XMage's card database (db/cards.h2 in the working directory) from a release's jars, as a
 * server does on its first start, for DumpXmageCards.java. Checked on 2026-11-29: the same 94,932
 * cards as the database a 1.4.63-V2 server built, in about 20 seconds.
 *
 * javac -cp 'mage-server/lib/*' ScanXmageCards.java
 * java -cp 'mage-server/lib/*:.' ScanXmageCards
 */
public class ScanXmageCards {
    public static void main(String[] args) {
        CardScanner.scan();
        System.exit(0);
    }
}
