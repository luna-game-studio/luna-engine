// Writes an object stream holding an application's own constraint settings and group filter
// classes, registered with the factory the way an application adds them.
//   user_classes <dir>   writes <dir>/user_classes.tof and <dir>/user_classes.bof
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/ObjectStream/ObjectStreamOut.h>
#include <Jolt/ObjectStream/TypeDeclarations.h>
#include <Jolt/Physics/Collision/GroupFilter.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Constraints/TwoBodyConstraint.h>
#include <Jolt/Physics/PhysicsScene.h>
#include <cstdio>

using namespace JPH;

// A rope between two bodies; only streamed, never created.
class TetherSettings : public TwoBodyConstraintSettings
{
public:
	JPH_DECLARE_SERIALIZABLE_VIRTUAL(JPH_NO_EXPORT, TetherSettings)

	virtual TwoBodyConstraint *Create(Body &, Body &) const override { return nullptr; }

	float mLength = 0.0f;
};

JPH_IMPLEMENT_SERIALIZABLE_VIRTUAL(TetherSettings)
{
	JPH_ADD_BASE_CLASS(TetherSettings, TwoBodyConstraintSettings)
	JPH_ADD_ATTRIBUTE(TetherSettings, mLength)
}

// Groups are teams; bodies of the same team do not collide.
class TeamFilter : public GroupFilter
{
public:
	JPH_DECLARE_SERIALIZABLE_VIRTUAL(JPH_NO_EXPORT, TeamFilter)

	virtual bool CanCollide(const CollisionGroup &inGroup1, const CollisionGroup &inGroup2) const override
	{
		return inGroup1.GetGroupID() != inGroup2.GetGroupID();
	}

	uint32 mNumTeams = 0;
};

JPH_IMPLEMENT_SERIALIZABLE_VIRTUAL(TeamFilter)
{
	JPH_ADD_BASE_CLASS(TeamFilter, GroupFilter)
	JPH_ADD_ATTRIBUTE(TeamFilter, mNumTeams)
}

int main(int argc, char **argv)
{
	if (argc != 2)
	{
		fprintf(stderr, "usage: user_classes <dir>\n");
		return 1;
	}
	RegisterDefaultAllocator();
	Factory::sInstance = new Factory();
	RegisterTypes();
	Factory::sInstance->Register(JPH_RTTI(TetherSettings));
	Factory::sInstance->Register(JPH_RTTI(TeamFilter));

	Ref<TeamFilter> teams = new TeamFilter();
	teams->mNumTeams = 4;
	Ref<PhysicsScene> scene = new PhysicsScene();
	for (int i = 0; i < 2; ++i)
	{
		BodyCreationSettings b(new SphereShapeSettings(0.5f), RVec3(2.0f * i, 1, 0), Quat::sIdentity(), EMotionType::Dynamic, 0);
		b.mCollisionGroup = CollisionGroup(teams, i, 0);
		scene->AddBody(b);
	}
	TetherSettings *tether = new TetherSettings();
	tether->mConstraintPriority = 4;
	tether->mUserData = 7;
	tether->mLength = 2.5f;
	scene->AddConstraint(tether, 0, 1);

	for (int b = 0; b < 2; ++b)
	{
		String file = String(argv[1]) + "/user_classes" + (b? ".bof" : ".tof");
		if (!ObjectStreamOut::sWriteObject(file.c_str(), b? ObjectStream::EStreamType::Binary : ObjectStream::EStreamType::Text, *scene))
		{
			fprintf(stderr, "failed to write %s\n", file.c_str());
			return 1;
		}
	}
	return 0;
}
