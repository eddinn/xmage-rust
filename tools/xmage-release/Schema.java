import java.io.BufferedReader;
import java.io.Externalizable;
import java.io.InputStreamReader;
import java.io.ObjectOutputStream;
import java.io.ObjectStreamClass;
import java.io.ObjectStreamField;
import java.io.Serializable;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.charset.StandardCharsets;

/**
 * Prints the serialization descriptor of each class named on standard input, in the format of
 * {@code xmage-rust protocol-schema}: its serialVersionUID, stream flags, serializable parent
 * and fields, and for an enum its constants. Run it with an XMage release's server jars on the
 * class path; tools/xmage-release/drift.py does this and compares the result with the client.
 */
public final class Schema {
    private Schema() {
    }

    public static void main(String[] args) throws Exception {
        BufferedReader input =
                new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String line;
        while ((line = input.readLine()) != null) {
            String name = line.trim();
            if (!name.isEmpty()) {
                describe(name);
            }
        }
    }

    private static void describe(String name) {
        Class<?> type;
        try {
            type = Class.forName(name, false, Schema.class.getClassLoader());
        } catch (ClassNotFoundException | LinkageError error) {
            System.out.println("missing " + name);
            return;
        }
        ObjectStreamClass stream = ObjectStreamClass.lookup(type);
        if (stream == null) {
            System.out.println("unserializable " + name);
            return;
        }
        // The flags ObjectOutputStream writes in a class descriptor.
        int flags = 0;
        if (hasWriteObject(type)) {
            flags |= 0x01;
        }
        if (Serializable.class.isAssignableFrom(type)) {
            flags |= 0x02;
        }
        if (Externalizable.class.isAssignableFrom(type)) {
            flags |= 0x04;
        }
        if (Enum.class.isAssignableFrom(type)) {
            flags |= 0x10;
        }
        Class<?> parent = type.getSuperclass();
        String parentName = parent != null && Serializable.class.isAssignableFrom(parent)
                ? parent.getName()
                : "-";
        System.out.printf("class %s %016x %d %s%n", name, stream.getSerialVersionUID(), flags,
                parentName);
        for (ObjectStreamField field : stream.getFields()) {
            String kind = field.isPrimitive()
                    ? String.valueOf(field.getTypeCode())
                    : field.getTypeString();
            System.out.printf("field %s %s%n", field.getName(), kind);
        }
        if (type.isEnum()) {
            for (Object constant : type.getEnumConstants()) {
                System.out.println("constant " + ((Enum<?>) constant).name());
            }
        }
    }

    private static boolean hasWriteObject(Class<?> type) {
        try {
            Method method = type.getDeclaredMethod("writeObject", ObjectOutputStream.class);
            int modifiers = method.getModifiers();
            return Modifier.isPrivate(modifiers) && !Modifier.isStatic(modifiers)
                    && method.getReturnType() == void.class;
        } catch (NoSuchMethodException error) {
            return false;
        }
    }
}
