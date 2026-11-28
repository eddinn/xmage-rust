import java.sql.*;
import java.io.*;
/**
 * Writes XMage's card list (set code, collector number, name) as tab-separated lines, from a copy
 * of an XMage server's card database (db/cards.h2.mv.db), for build-index.py.
 *
 * javac DumpXmageCards.java
 * java -cp h2-1.4.197.jar:. DumpXmageCards /path/to/copy/cards.h2 cards.tsv
 */
public class DumpXmageCards {
    public static void main(String[] args) throws Exception {
        Class.forName("org.h2.Driver");
        try (Connection c = DriverManager.getConnection("jdbc:h2:file:" + args[0] + ";ACCESS_MODE_DATA=r;IFEXISTS=TRUE", "", "");
             PrintWriter out = new PrintWriter(new FileWriter(args[1]))) {
            try (ResultSet r = c.createStatement().executeQuery("SELECT SETCODE, CARDNUMBER, NAME FROM CARD")) {
                while (r.next()) out.println(r.getString(1) + "\t" + r.getString(2) + "\t" + r.getString(3));
            }
        }
    }
}
