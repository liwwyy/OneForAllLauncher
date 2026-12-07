package oneforall.elyby.skin;

import java.util.Optional;
import java.util.UUID;

/** Bootstrap bridge. Only the public, signed texture is requested on the game's skin worker. */
public final class ElybyTextures {
    private static UUID registeredId;
    private static UUID offlineId;
    private static String name;
    private static boolean force;
    private static boolean local;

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
        String mode = System.getProperty("oneforall.forceSkin");
        local = "local".equals(mode) && Boolean.getBoolean("oneforall.localSkin.offlineAccount");
        force = local || "provider".equals(mode);
        return force || !registeredId.equals(offlineId);
    }

    public static Object packed(Object texture, Object profile, Class<?> propertyType) {
        if (force) {
            try {
                return !ForcedSkin.lookingUp() && own(profile) ? ForcedSkin.pack(texture, propertyType) : texture;
            } catch (ReflectiveOperationException | RuntimeException unavailable) {
                return texture;
            }
        }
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
        if (force) {
            if (ForcedSkin.lookingUp() || property == null) return null;
            try {
                return ForcedSkin.unpack(service, property, texturesType, local);
            } catch (ReflectiveOperationException | RuntimeException unavailable) {
                return null;
            }
        }
        if (property == null || MARKERS.get(property.getClass()).orElse(null) != property) return null;

        try {
            Object textures = verifiedTextures(service);
            if (textures != null) return textures;
        } catch (ReflectiveOperationException | RuntimeException error) {
            // A network failure or invalid signature keeps the default skin.
        }

        try {
            return texturesType.getField("EMPTY").get(null);
        } catch (ReflectiveOperationException | RuntimeException error) {
            return null;
        }
    }

    public static Object legacy(Object original, Object service, Object profile) {
        try {
            return force && !ForcedSkin.lookingUp() && own(profile)
                    ? ForcedSkin.legacy(original, service, profile, registeredId, name, local) : original;
        } catch (ReflectiveOperationException | RuntimeException unavailable) {
            return original;
        }
    }

    private static boolean own(Object profile) throws ReflectiveOperationException {
        return profile != null && (matches(profile, registeredId) || matches(profile, offlineId));
    }

    static boolean matches(Object profile, UUID id) throws ReflectiveOperationException {
        return id.equals(access(profile, "id", "getId")) && name.equals(access(profile, "name", "getName"));
    }

    static Object verifiedTextures(Object service) throws ReflectiveOperationException {
        Object result = service.getClass().getMethod("fetchProfile", UUID.class, boolean.class)
                .invoke(service, registeredId, true);
        if (result == null) return null;
        Object profile = result.getClass().getMethod("profile").invoke(result);
        if (profile == null || !matches(profile, registeredId)) return null;
        Object texture = service.getClass().getMethod("getPackedTextures", profile.getClass()).invoke(service, profile);
        if (texture == null || !Boolean.TRUE.equals(texture.getClass().getMethod("hasSignature").invoke(texture))) return null;
        // Authlib-injector scopes this validation to the configured provider.
        Object verified = service.getClass().getMethod("getSecurePropertyValue", texture.getClass()).invoke(service, texture);
        return verified == null ? null
                : service.getClass().getMethod("unpackTextures", texture.getClass()).invoke(service, texture);
    }

    static Object access(Object value, String current, String legacy) throws ReflectiveOperationException {
        try {
            return value.getClass().getMethod(current).invoke(value);
        } catch (NoSuchMethodException error) {
            return value.getClass().getMethod(legacy).invoke(value);
        }
    }
}
