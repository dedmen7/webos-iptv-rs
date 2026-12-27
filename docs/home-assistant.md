# Connect SIERUS to Home Assistant

SIERUS (formerly Orbis IPTV) can send playback updates to Home Assistant over your home network. Home Assistant can use those updates to activate a movie scene and restore normal lighting when you switch to live TV, a series, or radio.

You need a build of SIERUS with **Settings → Home Assistant**, introduced in **0.1.66**. Your device also needs to be able to reach your local Home Assistant address.

## 1. Set up a local webhook

Generate a long, unique webhook ID and store it in `secrets.yaml` under `orbis_playback_webhook`. Use a value that contains only letters, digits, hyphens, and underscores. For example, `python3 -c 'import secrets; print(secrets.token_urlsafe(32))'` generates a suitable ID. Keep the ID and the full webhook URL private.

Add this example to `configuration.yaml`. If you already have a `template:` section, add the list entry to that section. Check the configuration and reload **Template entities** from **Developer Tools → YAML**.

```yaml
template:
  - triggers:
      - trigger: webhook
        webhook_id: !secret orbis_playback_webhook
        allowed_methods: [POST]
        local_only: true
        id: playback
      - trigger: homeassistant
        event: start
        id: reset
    conditions:
      - condition: template
        value_template: >-
          {% if trigger.id == 'reset' %} true
          {% else %}
            {% set update = trigger.query %}
            {% set sent = update.get('sent', '0') | int(0) %}
            {% set previous = state_attr('binary_sensor.orbis_movie_active', 'sent') | int(0) %}
            {{ update.get('kind') in ['movie', 'live', 'series', 'radio', 'none']
               and update.get('state') in ['playing', 'paused', 'idle']
               and ((update.get('kind') == 'none') == (update.get('state') == 'idle'))
               and sent > previous
               and ((as_timestamp(now()) * 1000 - sent) | abs < 45000) }}
          {% endif %}
    binary_sensor:
      - name: Orbis movie active
        default_entity_id: binary_sensor.orbis_movie_active
        unique_id: orbis_movie_active
        auto_off: "00:00:45"
        state: >-
          {{ trigger.id == 'playback' and trigger.query.get('kind') == 'movie' }}
        attributes:
          sent: "{{ trigger.query.get('sent') | int(0) if trigger.id == 'playback' else 0 }}"
          playback_type: "{{ trigger.query.get('kind') if trigger.id == 'playback' else 'none' }}"
          playback_scene: "{{ trigger.query.get('scene', trigger.query.get('kind')) if trigger.id == 'playback' else 'idle' }}"
          playback_state: "{{ trigger.query.get('state') if trigger.id == 'playback' else 'idle' }}"
```

The sensor stays on during a movie, including pauses. It turns off when SIERUS reports a different playback type or stops sending updates for 45 seconds. The attributes show the last report. Use the sensor state to control your lights. See [Home Assistant’s webhook trigger documentation](https://www.home-assistant.io/docs/automation/trigger/#webhook-trigger).

## 2. Connect SIERUS on the TV

1. Open **Settings → Home Assistant** in SIERUS.
2. Paste the full URL into **Playback status webhook URL**. In the Dutch interface this is **Webhooklink voor afspeelstatus**. The URL has this form, using your own local address and webhook ID.

   ```text
   http://homeassistant.local:8123/api/webhook/REPLACE_WITH_YOUR_WEBHOOK_ID
   ```

3. Select **Save**. Start a movie and check `binary_sensor.orbis_movie_active` in **Developer Tools → States**. It should turn on. Switch to a live channel and check that the sensor turns off and `playback_type` changes to `live`.

SIERUS 1.5 adds an optional `scene` field alongside `kind`, `state` and `sent` (Unix milliseconds). The scene is `movie`, `series`, `live`, `sport`, `radio` or `idle`. Live sports use `kind=live` and `scene=sport` when the guide identifies the event. Catch-up stays in the live TV scene. Use the `playback_scene` attribute if you want separate lighting for these activities. No title or channel name is sent.

If updates fail, check that the TV can reach the Home Assistant address and that both devices have the correct time. A local IP address can help if the TV cannot resolve the hostname.

## 3. Use the sensor for movie lighting

Create your own movie and normal lighting scenes in Home Assistant. Add this automation using the YAML editor and replace the two scene IDs with yours.

```yaml
alias: Orbis movie lighting
triggers:
  - trigger: state
    entity_id: binary_sensor.orbis_movie_active
    to: "on"
    id: movie
  - trigger: state
    entity_id: binary_sensor.orbis_movie_active
    from: "on"
    to: "off"
    id: normal
actions:
  - action: scene.turn_on
    target:
      entity_id: "{{ 'scene.movie_lighting' if trigger.id == 'movie' else 'scene.normal_lighting' }}"
mode: restart
```
