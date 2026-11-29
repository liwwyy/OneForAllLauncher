package oneforall.elyby.skin;

import java.util.Optional;
import java.util.UUID;

/** Bootstrap bridge. Only the public, signed texture is requested on the game's skin worker. */
public final class ElybyTextures {
    private static UUID registeredId;
    private static UUID offlineId;
    private static String name;

    private static final ClassValue<Optional<Object>> MARKERS = new ClassValue<Optional<Object>>() {
        @Override
        protected Optional<Object> computeValue(Class<?> propertyType) {
            try {
                return Optional.of(propertyType.getConstructor(String.class, String.class)
                        .newInstance("oneforall.elyby.skin", UUID.randomUUID().toString()));
            } catch (ReflectiveOperationException | RuntimeException error) {
                return Optional.empty();
            }
        }
    };

    public static boolean configure(String options) {
        if (options == null) return false;
        String[] parts = options.split(",", 3);
        if (parts.length != 3 || parts[2].isEmpty()) return false;
        registeredId = UUID.fromString(parts[0]);
        offlineId = UUID.fromString(parts[1]);
        name = parts[2];
        return !registeredId.equals(offlineId);
    }

    public static Object packed(Object texture, Object profile, Class<?> propertyType) {
        if (texture != null || profile == null) return texture;
        try {
            if (offlineId.equals(access(profile, "id", "getId")) && name.equals(access(profile, "name", "getName"))) {
                // SkinManager keys its asynchronous lookup by this property. It still uses the server's UUID.
                return MARKERS.get(propertyType).orElse(null);
            }
        } catch (ReflectiveOperationException | RuntimeException error) {
            return null;
        }
        return null;
    }

    public static Object unpack(Object service, Object property, Class<?> texturesType) {
        if (property == null || MARKERS.get(property.getClass()).orElse(null) != property) return null;

        try {
            Object result = service.getClass().getMethod("fetchProfile", UUID.class, boolean.class)
                    .invoke(service, registeredId, true);
            if (result != null) {
                Object profile = result.getClass().getMethod("profile").invoke(result);
                if (profile != null && registeredId.equals(access(profile, "id", "getId"))
                        && name.equals(access(profile, "name", "getName"))) {
                    Object texture = service.getClass().getMethod("getPackedTextures", profile.getClass())
                            .invoke(service, profile);
                    if (texture != null && Boolean.TRUE.equals(texture.getClass().getMethod("hasSignature").invoke(texture))) {
                        // Use the injected session service for signature checks and the native decoder for texture URLs.
                        Object verified = service.getClass().getMethod("getSecurePropertyValue", texture.getClass())
                                .invoke(service, texture);
                        if (verified != null) {
                            return service.getClass().getMethod("unpackTextures", texture.getClass()).invoke(service, texture);
                        }
                    }
                }
            }
        } catch (ReflectiveOperationException | RuntimeException error) {
            // A network failure or invalid signature keeps the default skin.
        }

        try {
            return texturesType.getField("EMPTY").get(null);
        } catch (ReflectiveOperationException | RuntimeException error) {
            return null;
        }
    }

    private static Object access(Object value, String current, String legacy) throws ReflectiveOperationException {
        try {
            return value.getClass().getMethod(current).invoke(value);
        } catch (NoSuchMethodException error) {
            return value.getClass().getMethod(legacy).invoke(value);
        }
    }
}
